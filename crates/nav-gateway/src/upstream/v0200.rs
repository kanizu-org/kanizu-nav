//! The legacy `v0200` station-guide API (`docs/backend-provider-contract.md` §3).
//!
//! Every `v0200` convention ends in this file: form-encoded POST bodies,
//! string-or-number `EPSG:3857` coordinates, `rflag`, `time_week1..3`,
//! `"t"`/`"f"` flags, `<br>` in labels. Wire field names appear here as
//! string literals and nowhere else in the crate.
//!
//! The gateway calls the catalogue endpoints only. It never calls
//! `Route/getRoute*`: routing is local to the client (ADR-05), and a route
//! request would carry a traveller's position off the device.

use std::collections::BTreeMap;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream::{self, StreamExt};
use serde_json::Value;

use super::hours::{self, HoursWindow};
use super::{OperationStatus, SourcePoint, UpstreamData, UpstreamEntity, UpstreamError, UpstreamOperation, UpstreamProvider};
use crate::config::V0200Config;
use crate::model::L10n;

const FACILITY_LIST: &str = "FacilityList/getFacilityList";
const STORE_LIST: &str = "FacilityList/getStoreList";
const DETAIL: &str = "FacilityList/getDetail";
const OPERATION_INFO: &str = "OperationInfo/getOperationInfoList";

const LANGUAGES: [&str; 2] = ["ja", "en"];

/// `v0200` facility category → the directory's category id.
const FACILITY_CATEGORIES: [(&str, &str); 12] = [
    ("mv", "vertical_transport"),
    ("gate", "ticket_gate"),
    ("home", "platform"),
    ("locker", "coin_locker"),
    ("toilet", "restroom"),
    ("rest", "waiting_area"),
    ("bus", "bus_stop"),
    ("highlight", "landmark"),
    ("info", "information"),
    ("atm", "atm"),
    ("hospital", "medical"),
    ("police", "police"),
];

/// `v0200` store flag field → the directory's category id.
const STORE_FLAGS: [(&str, &str); 5] = [
    ("category_restaurant", "restaurant"),
    ("category_bento", "takeaway"),
    ("category_souvenir", "souvenir"),
    ("category_shopping", "shopping"),
    ("category_service", "service"),
];

// ------------------------------------------------------------ wire coercion

/// A string field, tolerating numbers and `null`. `<br>` becomes a space and
/// any other markup is dropped: upstream text is never passed on as HTML.
fn text(item: &Value, field: &str) -> String {
    let raw = match &item[field] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return String::new(),
    };
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for c in raw.chars() {
        match c {
            '<' => {
                in_tag = true;
                out.push(' ');
            }
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A number that may arrive as a JSON number or a numeric string.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
    .filter(|v: &f64| v.is_finite())
}

/// `true`, `1`, `"1"`, `"t"`, `"true"` — the flag spellings the contract lists.
fn flag(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|v| v != 0.0),
        Value::String(s) => matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "t" | "true"),
        _ => false,
    }
}

/// Digits after the decimal point that the upstream wrote.
///
/// A string keeps its trailing zeros: `"15500000.00"` was formatted to the
/// centimetre. A JSON number does not: `15500000.0` and `15500000` are the
/// same number, so only significant digits count.
fn declared_decimals(value: &Value) -> u32 {
    let (written, significant_only) = match value {
        Value::String(s) => (s.trim().to_owned(), false),
        Value::Number(n) => (n.to_string(), true),
        _ => return 0,
    };
    if written.contains(['e', 'E']) {
        return 0;
    }
    let fraction = written.split_once('.').map_or("", |(_, fraction)| fraction);
    let fraction = if significant_only { fraction.trim_end_matches('0') } else { fraction };
    fraction.len() as u32
}

/// `point`: `[x, y]` in `EPSG:3857`, each a number or a numeric string.
fn point(item: &Value) -> Option<SourcePoint> {
    let components = item["point"].as_array()?;
    let (x, y) = (number(components.first()?)?, number(components.get(1)?)?);
    let decimals = declared_decimals(&components[0]).max(declared_decimals(&components[1])).min(6);
    Some(SourcePoint { x, y, quantum_m: 10f64.powi(-(decimals as i32)) })
}

/// `application/x-www-form-urlencoded` serialisation of `pairs`.
pub fn encode_form(pairs: &[(&str, &str)]) -> String {
    fn escape(text: &str, out: &mut String) {
        for byte in text.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => out.push(char::from(byte)),
                b' ' => out.push('+'),
                other => out.push_str(&format!("%{other:02X}")),
            }
        }
    }
    let mut body = String::new();
    for (key, value) in pairs {
        if !body.is_empty() {
            body.push('&');
        }
        escape(key, &mut body);
        body.push('=');
        escape(value, &mut body);
    }
    body
}

// ----------------------------------------------------------------- assembly

/// One list response: which request produced it, and its items.
#[derive(Debug, Clone)]
pub struct ListPage {
    pub store: bool,
    pub language: &'static str,
    /// The facility category requested; empty for stores.
    pub category: String,
    pub items: Vec<Value>,
}

/// One `getDetail` response item.
#[derive(Debug, Clone)]
pub struct DetailPage {
    pub id: String,
    pub language: &'static str,
    pub item: Value,
}

#[derive(Default)]
struct Draft {
    name: L10n,
    area: L10n,
    categories: Vec<String>,
    /// The `v0200` category to ask `getDetail` with.
    detail_category: String,
    floor_code: String,
    point: Option<SourcePoint>,
    fare_flag: Option<i32>,
    website: Option<String>,
    availability_url: Option<String>,
    external_lon_lat: Option<[f64; 2]>,
    wants_detail: bool,
    hours: Vec<HoursWindow>,
    deleted: bool,
}

fn localized(slot: &mut L10n, language: &str, value: String) {
    match language {
        "ja" => slot.ja = value,
        _ => slot.en = value,
    }
}

fn non_empty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

/// Merges per-language list pages into drafts keyed by entity id. Japanese
/// is the reference language: an entity missing from the English list keeps
/// its Japanese name.
fn merge_lists(pages: &[ListPage], availability_field: Option<&str>) -> (BTreeMap<String, Draft>, BTreeMap<String, Draft>, Vec<String>) {
    let (mut facilities, mut stores) = (BTreeMap::<String, Draft>::new(), BTreeMap::<String, Draft>::new());
    let mut warnings = Vec::new();
    for page in pages {
        for item in &page.items {
            let id = text(item, "symbol_id");
            if id.is_empty() {
                warnings.push(format!("a {} record without an id was dropped", if page.store { "store" } else { "facility" }));
                continue;
            }
            let draft = if page.store { stores.entry(id).or_default() } else { facilities.entry(id).or_default() };
            localized(&mut draft.name, page.language, text(item, "name"));
            if page.store {
                localized(&mut draft.area, page.language, text(item, "area_name"));
                for (field, category) in STORE_FLAGS {
                    if flag(&item[field]) && !draft.categories.iter().any(|c| c == category) {
                        draft.categories.push(category.to_owned());
                    }
                }
                draft.wants_detail |= flag(&item["is_show_detail"]);
                draft.website = draft.website.take().or_else(|| non_empty(text(item, "store_hp_for_list")));
                if let Some(field) = availability_field {
                    draft.availability_url = draft.availability_url.take().or_else(|| non_empty(text(item, field)));
                }
            } else {
                let category = FACILITY_CATEGORIES.iter().find(|(wire, _)| *wire == page.category).map_or(page.category.as_str(), |(_, id)| id);
                if !draft.categories.iter().any(|c| c == category) {
                    draft.categories.push(category.to_owned());
                }
                draft.detail_category.clone_from(&page.category);
                draft.wants_detail = true;
            }
            draft.fare_flag = draft.fare_flag.or_else(|| number(&item["rflag"]).map(|v| v as i32));
            if draft.floor_code.is_empty() {
                draft.floor_code = text(item, "floor");
            }
            draft.point = draft.point.or_else(|| point(item));
            if flag(&item["is_map_link"]) {
                draft.external_lon_lat = draft.external_lon_lat.or_else(|| Some([number(&item["longitude"])?, number(&item["latitude"])?]));
            }
        }
    }
    (facilities, stores, warnings)
}

fn hours_of(ja: Option<&Value>, en: Option<&Value>) -> Vec<HoursWindow> {
    let null = Value::Null;
    let (ja, en) = (ja.unwrap_or(&null), en.unwrap_or(&null));
    (1..=3)
        .filter_map(|n| {
            let field = |stem: &str, item: &Value| text(item, &format!("{stem}{n}"));
            let pick = |stem: &str| Some(field(stem, ja)).filter(|v| !v.is_empty()).unwrap_or_else(|| field(stem, en));
            hours::window(L10n::new(field("time_week", ja), field("time_week", en)), &pick("time_open"), &pick("time_close"))
        })
        .collect()
}

fn operation_status(label: &L10n) -> OperationStatus {
    let (ja, en) = (label.ja.as_str(), label.en.to_lowercase());
    if ["見合わせ", "運休", "運転中止"].iter().any(|w| ja.contains(w)) || en.contains("suspend") || en.contains("cancel") {
        OperationStatus::Suspended
    } else if ja.contains("遅延") || ja.contains("遅れ") || en.contains("delay") {
        OperationStatus::Delayed
    } else if ja.contains("平常") || ja.contains("通常") || en.contains("normal") || en.contains("on time") {
        OperationStatus::Normal
    } else {
        OperationStatus::Notice
    }
}

fn operations_of(ja: &[Value], en: &[Value]) -> Vec<UpstreamOperation> {
    ja.iter()
        .filter_map(|item| {
            let line_code = text(item, "lin_cd");
            let english = en.iter().find(|other| text(other, "lin_cd") == line_code);
            let pair = |field: &str| {
                let ja = text(item, field);
                let en = english.map(|other| text(other, field)).filter(|v| !v.is_empty()).unwrap_or_else(|| ja.clone());
                L10n { ja, en }
            };
            let line_name = pair("lin_nm");
            if line_code.is_empty() && line_name.ja.is_empty() {
                return None;
            }
            let status_label = pair("ope_nm");
            Some(UpstreamOperation {
                line_code,
                status: operation_status(&status_label),
                line_name,
                status_label,
                message: pair("txt"),
                updated_at: non_empty(text(item, "dt")),
            })
        })
        .collect()
}

fn finish(id: String, draft: Draft) -> UpstreamEntity {
    let mut name = draft.name;
    if name.en.is_empty() {
        name.en.clone_from(&name.ja);
    }
    if name.ja.is_empty() {
        name.ja.clone_from(&name.en);
    }
    let area = Some(draft.area).filter(|a| !a.ja.is_empty() || !a.en.is_empty()).map(|mut a| {
        if a.en.is_empty() {
            a.en.clone_from(&a.ja);
        }
        a
    });
    UpstreamEntity {
        id,
        name,
        categories: draft.categories,
        floor_code: draft.floor_code,
        point: draft.point,
        fare_flag: draft.fare_flag,
        area,
        hours: draft.hours,
        website: draft.website,
        availability_url: draft.availability_url,
        external_lon_lat: draft.external_lon_lat,
    }
}

/// Turns raw `v0200` responses into provider-neutral data. Pure, so the
/// whole wire contract is testable without a socket.
pub fn assemble(
    lists: &[ListPage],
    details: &[DetailPage],
    operations_ja: &[Value],
    operations_en: &[Value],
    availability_field: Option<&str>,
) -> UpstreamData {
    let (mut facilities, mut stores, mut warnings) = merge_lists(lists, availability_field);
    for (kind, drafts) in [("facility", &mut facilities), ("store", &mut stores)] {
        for (id, draft) in drafts.iter_mut() {
            let detail = |language: &str| details.iter().find(|d| d.id == *id && d.language == language).map(|d| &d.item);
            let (ja, en) = (detail("ja"), detail("en"));
            draft.deleted = [ja, en].into_iter().flatten().any(|item| flag(&item["delete_flg"]));
            draft.hours = hours_of(ja, en);
            if let Some(item) = ja.or(en) {
                draft.website = draft.website.take().or_else(|| non_empty(text(item, "link_hp")));
            }
            if draft.name.ja.is_empty() && draft.name.en.is_empty() {
                warnings.push(format!("{kind} {id} has no name in either language"));
            }
        }
        drafts.retain(|_, draft| !draft.deleted);
    }
    UpstreamData {
        facilities: facilities.into_iter().map(|(id, draft)| finish(id, draft)).collect(),
        stores: stores.into_iter().map(|(id, draft)| finish(id, draft)).collect(),
        operations: operations_of(operations_ja, operations_en),
        warnings,
    }
}

// ----------------------------------------------------------------- provider

pub struct V0200Provider {
    http: reqwest::Client,
    config: V0200Config,
    /// Private wire name of the availability-URL field, when the deployment has one.
    availability_field: Option<String>,
}

impl V0200Provider {
    pub fn new(config: V0200Config) -> Self {
        let http = reqwest::Client::builder()
            .timeout(config.timeout)
            .connect_timeout(config.timeout.min(Duration::from_secs(5)))
            // A redirect would replay the form body, caller id included, at
            // whatever host the upstream names.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("reqwest client with static settings");
        Self { http, config, availability_field: None }
    }

    pub fn with_availability_field(mut self, field: Option<String>) -> Self {
        self.availability_field = field;
        self
    }

    /// The request body for `endpoint`: the three common parameters, then `params`.
    fn form(&self, language: &str, params: &[(&str, &str)]) -> String {
        let mut pairs = vec![("api_version", self.config.api_version.as_str()), ("language", language), ("id", self.config.api_user_id.expose())];
        pairs.extend_from_slice(params);
        encode_form(&pairs)
    }

    async fn call(&self, endpoint: &'static str, language: &str, params: &[(&str, &str)]) -> Result<Value, UpstreamError> {
        // `reqwest::Error` prints the request URL. It is classified and
        // dropped here so the endpoint cannot ride an error into a log line.
        let classify = |error: reqwest::Error| if error.is_timeout() { UpstreamError::Timeout } else { UpstreamError::Unreachable };
        let url = format!("{}/{endpoint}", self.config.base_url.expose().trim_end_matches('/'));
        let response = self
            .http
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded; charset=UTF-8")
            .header(reqwest::header::ACCEPT, "application/json")
            .body(self.form(language, params))
            .send()
            .await
            .map_err(classify)?;
        let status = response.status();
        if status.is_server_error() {
            return Err(UpstreamError::Unavailable(status.as_u16()));
        }
        if !status.is_success() {
            return Err(UpstreamError::Rejected(status.as_u16()));
        }
        // The body is parsed and discarded on failure, never quoted.
        let body = response.bytes().await.map_err(classify)?;
        serde_json::from_slice(&body).map_err(|_| UpstreamError::Decode(endpoint))
    }

    async fn list(&self, endpoint: &'static str, key: &'static str, language: &'static str, params: &[(&str, &str)]) -> Result<Vec<Value>, UpstreamError> {
        match self.call(endpoint, language, params).await?.get_mut(key).map(Value::take) {
            Some(Value::Array(items)) => Ok(items),
            _ => Err(UpstreamError::Decode(endpoint)),
        }
    }

    async fn operations(&self) -> Result<(Vec<Value>, Vec<Value>), UpstreamError> {
        let (ja, en) = tokio::join!(self.list(OPERATION_INFO, "operationInfo", "ja", &[]), self.list(OPERATION_INFO, "operationInfo", "en", &[]));
        Ok((ja?, en?))
    }
}

/// Runs `jobs` at most `limit` at a time and stops at the first failure.
async fn run_all<T, F>(jobs: Vec<F>, limit: usize) -> Result<Vec<T>, UpstreamError>
where
    F: std::future::Future<Output = Result<T, UpstreamError>>,
{
    let mut results = Vec::with_capacity(jobs.len());
    let mut running = stream::iter(jobs).buffer_unordered(limit.max(1));
    while let Some(result) = running.next().await {
        results.push(result?);
    }
    Ok(results)
}

#[async_trait]
impl UpstreamProvider for V0200Provider {
    fn kind(&self) -> &'static str {
        "v0200"
    }

    async fn fetch(&self) -> Result<UpstreamData, UpstreamError> {
        let limit = self.config.max_concurrent_requests;

        let mut list_jobs = Vec::new();
        for language in LANGUAGES {
            for category in &self.config.facility_categories {
                list_jobs.push((false, language, category.clone()));
            }
            if self.config.store_categories.is_empty() {
                list_jobs.push((true, language, String::new()));
            }
            for category in &self.config.store_categories {
                list_jobs.push((true, language, category.clone()));
            }
        }
        let lists = run_all(
            list_jobs
                .into_iter()
                .map(|(store, language, category)| async move {
                    let mut params = vec![("listType", if store { "genre" } else { "category" })];
                    if !category.is_empty() {
                        params.push(("category", category.as_str()));
                    }
                    let items = self.list(if store { STORE_LIST } else { FACILITY_LIST }, "list", language, &params).await?;
                    Ok(ListPage { store, language, category: if store { String::new() } else { category }, items })
                })
                .collect(),
            limit,
        )
        .await?;

        // `getDetail` carries the opening hours and the deletion flag.
        let (facilities, stores, _) = merge_lists(&lists, None);
        let mut detail_jobs = Vec::new();
        for (store, drafts) in [(false, &facilities), (true, &stores)] {
            for (id, draft) in drafts.iter().filter(|(_, draft)| draft.wants_detail) {
                for language in LANGUAGES {
                    detail_jobs.push((store, id.clone(), draft.detail_category.clone(), language));
                }
            }
        }
        let details = run_all(
            detail_jobs
                .into_iter()
                .map(|(store, id, category, language)| async move {
                    let mut params = vec![("detailType", if store { "store" } else { "facility" }), ("param", id.as_str())];
                    if !store {
                        params.push(("searchCategory", category.as_str()));
                    }
                    let item = self.list(DETAIL, "detailData", language, &params).await?.into_iter().next().unwrap_or(Value::Null);
                    Ok(DetailPage { id, language, item })
                })
                .collect(),
            limit,
        )
        .await?;

        let (operations_ja, operations_en) = self.operations().await?;
        Ok(assemble(&lists, &details, &operations_ja, &operations_en, self.availability_field.as_deref()))
    }

    async fn fetch_operations(&self) -> Result<Vec<UpstreamOperation>, UpstreamError> {
        let (ja, en) = self.operations().await?;
        Ok(operations_of(&ja, &en))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::config::Secret;
    use crate::upstream::Day;

    /// The contract's own worked example (§3.1), byte for byte.
    #[test]
    fn form_encoding_matches_the_contract_example() {
        let body = encode_form(&[
            ("api_version", "00001"),
            ("language", "ja"),
            ("id", "<RUNTIME_API_USER_ID>"),
            ("start", r#"{"floor":"F1","coordinate":[15500000.0,4250000.0],"symbol_id":"map_click"}"#),
            ("goal", r#"{"floor":"B1","coordinate":[15500050.0,4250021.25],"symbol_id":"SYM_0001"}"#),
            ("isBarrierfreeRoute", "true"),
        ]);
        assert_eq!(
            body,
            "api_version=00001&language=ja&id=%3CRUNTIME_API_USER_ID%3E&start=%7B%22floor%22%3A%22F1%22%2C%22coordinate%22%3A%5B15500000.0%2C4250000.0%5D%2C%22symbol_id%22%3A%22map_click%22%7D&goal=%7B%22floor%22%3A%22B1%22%2C%22coordinate%22%3A%5B15500050.0%2C4250021.25%5D%2C%22symbol_id%22%3A%22SYM_0001%22%7D&isBarrierfreeRoute=true"
        );
        assert_eq!(
            encode_form(&[("keyword", "コインロッカー 東口")]),
            "keyword=%E3%82%B3%E3%82%A4%E3%83%B3%E3%83%AD%E3%83%83%E3%82%AB%E3%83%BC+%E6%9D%B1%E5%8F%A3"
        );
    }

    #[test]
    fn every_request_carries_the_three_common_parameters() {
        let provider = V0200Provider::new(V0200Config::new(Secret::new("https://api.example.invalid/station-guide/"), Secret::new("RUNTIME-USER-0001")));
        assert_eq!(
            provider.form("en", &[("listType", "category"), ("category", "toilet")]),
            "api_version=00001&language=en&id=RUNTIME-USER-0001&listType=category&category=toilet"
        );
    }

    #[test]
    fn coordinates_coerce_from_strings_and_numbers() {
        let strings = point(&json!({ "point": ["15500000.00", "4250000.00"] })).unwrap();
        assert_eq!((strings.x, strings.y, strings.quantum_m), (15_500_000.0, 4_250_000.0, 0.01));
        let numbers = point(&json!({ "point": [15500000.25, 4250000.5] })).unwrap();
        assert_eq!((numbers.x, numbers.y, numbers.quantum_m), (15_500_000.25, 4_250_000.5, 0.01));
        let mixed = point(&json!({ "point": ["15500012.4", 4250000] })).unwrap();
        assert_eq!(mixed.quantum_m, 0.1);
        // Whole metres, however they are spelled, are low precision.
        for coarse in [json!([15500000, 4250000]), json!(["15500000", "4250000"]), json!([15500000.0, 4250000.0]), json!([" 15500000 ", 4.25e6])] {
            assert_eq!(point(&json!({ "point": coarse })).unwrap().quantum_m, 1.0, "{coarse}");
        }
        for bad in [json!(null), json!([]), json!(["x", "y"]), json!([1.0]), json!("15500000,4250000"), json!([null, 1])] {
            assert_eq!(point(&json!({ "point": bad })), None, "{bad}");
        }
    }

    #[test]
    fn flags_and_text_tolerate_every_documented_spelling() {
        for truthy in [json!(true), json!(1), json!("1"), json!("t"), json!("true"), json!("T")] {
            assert!(flag(&truthy), "{truthy}");
        }
        for falsy in [json!(false), json!(0), json!("0"), json!("f"), json!(""), json!(null), json!("no")] {
            assert!(!flag(&falsy), "{falsy}");
        }
        let item = json!({ "label": "中央口<br>きっぷうりば", "evil": "<script>alert(1)</script>Kiosk", "n": 42, "nil": null });
        assert_eq!(text(&item, "label"), "中央口 きっぷうりば");
        assert_eq!(text(&item, "evil"), "alert(1) Kiosk");
        assert_eq!(text(&item, "n"), "42");
        assert_eq!(text(&item, "nil"), "");
        assert_eq!(text(&item, "missing"), "");
    }

    fn page(store: bool, language: &'static str, category: &str, items: Value) -> ListPage {
        ListPage { store, language, category: category.into(), items: items.as_array().unwrap().clone() }
    }

    #[test]
    fn assembles_bilingual_entities_with_hours_and_fare_flags() {
        let lists = [
            page(
                false,
                "ja",
                "toilet",
                json!([{ "symbol_id": "F-01", "name": "多機能トイレ", "floor": "F1", "point": ["1113194.91", "5621521.49"], "rflag": "1" }]),
            ),
            page(
                false,
                "en",
                "toilet",
                json!([{ "symbol_id": "F-01", "name": "Accessible Restroom", "floor": "F1", "point": ["1113194.91", "5621521.49"], "rflag": 1 }]),
            ),
            page(false, "ja", "gate", json!([{ "symbol_id": "F-02", "name": "中央改札", "floor": "F2", "point": [1113200, 5621500], "rflag": 9 }])),
            page(
                true,
                "ja",
                "",
                json!([
                    { "symbol_id": "S-01", "name": "ひなた珈琲", "floor": "F2", "point": ["1113180.10", "5621530.20"], "category_restaurant": "1", "category_bento": 0,
                      "is_show_detail": "true", "area_name": "東口モール", "store_hp_for_list": "https://shop.example.invalid/hinata", "vacancy_link": "https://live.example.invalid/hinata" },
                    { "symbol_id": "S-02", "name": "閉店した店", "floor": "F1", "point": ["1113181.00", "5621531.00"], "is_show_detail": 1 },
                    { "symbol_id": "S-03", "name": "駅前ホール", "floor": "", "is_map_link": "t", "longitude": "10.0021", "latitude": 45.0013 },
                    { "name": "名無し" }
                ]),
            ),
            page(
                true,
                "en",
                "",
                json!([{ "symbol_id": "S-01", "name": "Hinata Coffee", "floor": "F2", "category_restaurant": true, "area_name": "East Mall" }]),
            ),
        ];
        let details = [
            DetailPage {
                id: "S-01".into(),
                language: "ja",
                item: json!({ "time_week1": "平日", "time_open1": "7:00", "time_close1": "22:00", "time_week2": "土日祝", "time_open2": "８：００", "time_close2": "25:00", "delete_flg": "0" }),
            },
            DetailPage { id: "S-01".into(), language: "en", item: json!({ "time_week1": "Weekdays", "time_week2": "Sat, Sun & Holidays" }) },
            DetailPage { id: "S-02".into(), language: "ja", item: json!({ "delete_flg": "1" }) },
        ];
        let ops_ja = [json!({ "lin_cd": "AB", "lin_nm": "青葉線", "ope_nm": "遅延", "txt": "信号確認のため<br>遅れています", "dt": "2030-01-01 08:55" })];
        let ops_en = [json!({ "lin_cd": "AB", "lin_nm": "Aoba Line", "ope_nm": "Delayed", "txt": "Delays due to a signal check" })];
        let data = assemble(&lists, &details, &ops_ja, &ops_en, Some("vacancy_link"));

        let restroom = &data.facilities[0];
        assert_eq!((restroom.id.as_str(), restroom.name.clone()), ("F-01", L10n::new("多機能トイレ", "Accessible Restroom")));
        assert_eq!(restroom.categories, ["restroom"]);
        assert_eq!((restroom.fare_flag, restroom.point.unwrap().quantum_m), (Some(1), 0.01));
        let gate = &data.facilities[1];
        assert_eq!((gate.name.en.as_str(), gate.fare_flag, gate.point.unwrap().quantum_m), ("中央改札", Some(9), 1.0), "Japanese fills a missing English name");

        assert_eq!(data.stores.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["S-01", "S-03"], "the soft-deleted store is suppressed");
        let cafe = &data.stores[0];
        assert_eq!(cafe.name, L10n::new("ひなた珈琲", "Hinata Coffee"));
        assert_eq!(cafe.categories, ["restaurant"]);
        assert_eq!(cafe.area, Some(L10n::new("東口モール", "East Mall")));
        assert_eq!(cafe.availability_url.as_deref(), Some("https://live.example.invalid/hinata"));
        assert_eq!(cafe.hours.len(), 2);
        assert_eq!(cafe.hours[0].days, [Day::Mon, Day::Tue, Day::Wed, Day::Thu, Day::Fri]);
        assert_eq!(cafe.hours[0].label, L10n::new("平日", "Weekdays"));
        assert_eq!((cafe.hours[1].opens.as_deref(), cafe.hours[1].closes.as_deref(), cafe.hours[1].closes_next_day), (Some("08:00"), Some("01:00"), true));
        assert_eq!(data.stores[1].external_lon_lat, Some([10.0021, 45.0013]));
        assert!(data.stores[1].point.is_none());

        assert_eq!(data.operations.len(), 1);
        assert_eq!(data.operations[0].status, OperationStatus::Delayed);
        assert_eq!(data.operations[0].line_name, L10n::new("青葉線", "Aoba Line"));
        assert_eq!(data.operations[0].message.ja, "信号確認のため 遅れています");
        assert_eq!(data.warnings.len(), 1, "{:?}", data.warnings);
    }

    #[test]
    fn classifies_operation_status_in_both_languages() {
        for (ja, en, status) in [
            ("平常運転", "Normal", OperationStatus::Normal),
            ("遅延", "Delayed", OperationStatus::Delayed),
            ("運転見合わせ", "Suspended", OperationStatus::Suspended),
            ("", "Service suspended", OperationStatus::Suspended),
            ("お知らせ", "Notice", OperationStatus::Notice),
        ] {
            assert_eq!(operation_status(&L10n::new(ja, en)), status, "{ja} / {en}");
        }
    }
}
