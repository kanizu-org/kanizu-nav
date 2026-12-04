//! UniFFI surface for Swift and Kotlin (ADR-01).
//!
//! Generate bindings from the built library, for example:
//!
//! ```text
//! cargo build -p knz-ffi --release --features uniffi
//! uniffi-bindgen generate --library target/release/libknz_ffi.a --language swift --out-dir bindings/
//! ```
//!
//! Objects are `Send + Sync`: a package is immutable, and a session
//! serialises its own calls, so either may be touched from any dispatcher
//! or actor. Mesh bytes are not copied through the FFI: [`KnzPackage::glb_location`]
//! tells the host where the GLB sits in the `.knznav` file so it can map
//! that range itself and hand it to its renderer.

use std::sync::{Arc, Mutex};

use knz_core::package::GlbSlice;
use knz_core::routing::Fence;

use crate::api::{parse_verify, ApiError, Package, Session, StationSummary};

#[derive(Debug, uniffi::Error)]
pub enum KnzError {
    /// `code` is stable and machine-readable; `message` is for logs.
    Failed { code: String, message: String },
}

impl std::fmt::Display for KnzError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self::Failed { code, message } = self;
        write!(f, "{code}: {message}")
    }
}

impl std::error::Error for KnzError {}

impl From<ApiError> for KnzError {
    fn from(error: ApiError) -> Self {
        Self::Failed { code: error.code, message: error.message }
    }
}

/// Where a GLB sits inside the `.knznav` file.
#[derive(Debug, Clone, uniffi::Record)]
pub struct GlbLocation {
    pub file_offset: u64,
    pub len: u64,
    /// `file_offset` is a multiple of 64 (guaranteed from schema 1.1).
    pub aligned: bool,
}

impl From<GlbSlice<'_>> for GlbLocation {
    fn from(glb: GlbSlice<'_>) -> Self {
        Self { file_offset: glb.file_offset, len: glb.bytes.len() as u64, aligned: glb.aligned }
    }
}

/// Identifies the package and overlay state a result was computed from.
/// Fences order by `package_generation`, then `overlay_revision`; drop any
/// callback whose fence is older than the newest one already shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct FenceRecord {
    pub package_generation: u64,
    pub overlay_revision: u64,
}

impl From<Fence> for FenceRecord {
    fn from(fence: Fence) -> Self {
        Self { package_generation: fence.package_generation, overlay_revision: fence.overlay_revision }
    }
}

/// The headline facts about a package, without parsing `info_json`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StationSummaryRecord {
    pub station_id: String,
    pub schema_version: String,
    pub name_ja: String,
    pub name_en: String,
    /// Floors the manifest lists: one per building per storey.
    pub raw_floor_count: u32,
    /// Distinct floor meshes once buildings sharing a storey are merged.
    pub dedup_floor_count: u32,
    pub node_count: u32,
    pub edge_count: u32,
    pub poi_count: u32,
    /// Every STORE entry starts on a 64-byte offset.
    pub all_store_aligned_64: bool,
}

impl From<StationSummary> for StationSummaryRecord {
    fn from(summary: StationSummary) -> Self {
        let StationSummary {
            station_id,
            schema_version,
            name_ja,
            name_en,
            raw_floor_count,
            dedup_floor_count,
            node_count,
            edge_count,
            poi_count,
            all_store_aligned_64,
        } = summary;
        Self { station_id, schema_version, name_ja, name_en, raw_floor_count, dedup_floor_count, node_count, edge_count, poi_count, all_store_aligned_64 }
    }
}

#[derive(uniffi::Object)]
pub struct KnzPackage {
    inner: Package,
}

#[uniffi::export]
impl KnzPackage {
    /// Memory-maps the package at `path`. `verify` is `"full"`, `"index"` or `"none"`.
    #[uniffi::constructor]
    pub fn open(path: String, verify: String) -> Result<Arc<Self>, KnzError> {
        Ok(Arc::new(Self { inner: Package::open_path(&path, parse_verify(&verify)?)? }))
    }

    #[uniffi::constructor]
    pub fn from_bytes(bytes: Vec<u8>, verify: String) -> Result<Arc<Self>, KnzError> {
        Ok(Arc::new(Self { inner: Package::from_vec(bytes, parse_verify(&verify)?)? }))
    }

    pub fn generation(&self) -> u64 {
        self.inner.generation()
    }

    pub fn summary(&self) -> StationSummaryRecord {
        self.inner.summary().into()
    }

    pub fn info_json(&self) -> String {
        self.inner.info().to_string()
    }

    pub fn pois_json(&self) -> String {
        self.inner.pois().to_string()
    }

    pub fn glb_location(&self, path: String) -> Result<GlbLocation, KnzError> {
        Ok(self.inner.glb(&path)?.into())
    }

    /// The floor mesh of `level_id`; levels sharing a storey share one mesh.
    pub fn floor_glb_location(&self, level_id: String) -> Result<GlbLocation, KnzError> {
        Ok(self.inner.floor_glb(&level_id)?.into())
    }

    /// A copy of the GLB, for hosts that cannot map the file themselves.
    pub fn glb_copy(&self, path: String) -> Result<Vec<u8>, KnzError> {
        Ok(self.inner.glb(&path)?.bytes.to_vec())
    }
}

#[derive(uniffi::Object)]
pub struct KnzSession {
    inner: Mutex<Session>,
}

#[uniffi::export]
impl KnzSession {
    #[uniffi::constructor]
    pub fn new(package: Arc<KnzPackage>) -> Arc<Self> {
        Arc::new(Self { inner: Mutex::new(Session::new(&package.inner)) })
    }

    /// See [`Session::call`](crate::api::Session::call) for methods and payloads.
    pub fn call(&self, method: String, payload_json: String) -> Result<String, KnzError> {
        Ok(self.session().call(&method, payload_json.as_bytes())?)
    }

    /// The fence a result computed right now would carry.
    pub fn fence(&self) -> FenceRecord {
        self.session().fence().into()
    }

    /// Parks a downloaded update beside the trip in progress. False when
    /// `package` is not a newer load than the session already has.
    pub fn stage_package(&self, package: Arc<KnzPackage>) -> bool {
        self.session().stage_package(&package.inner)
    }

    /// Swaps in the staged package between trips and returns the new fence;
    /// `None` when nothing is staged. Ends the active guidance.
    pub fn commit_staged_package(&self) -> Option<FenceRecord> {
        self.session().commit_staged_package().map(FenceRecord::from)
    }
}

impl KnzSession {
    fn session(&self) -> std::sync::MutexGuard<'_, Session> {
        // A panic in an earlier call poisons the lock but not the data model.
        self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

#[uniffi::export]
pub fn knz_abi_version() -> u32 {
    crate::ABI_VERSION
}

#[cfg(test)]
mod tests {
    use knz_core::testkit::{demo_station, DemoOptions, NOW_MS};
    use serde_json::{json, Value};

    use super::*;

    fn open(options: &DemoOptions) -> Arc<KnzPackage> {
        KnzPackage::from_bytes(demo_station(options).build(), "full".into()).expect("synthetic package opens")
    }

    #[test]
    fn typed_records_mirror_the_json_bridge() {
        let package = open(&DemoOptions::v1_1());
        let info: Value = serde_json::from_str(&package.info_json()).unwrap();
        let summary = package.summary();
        assert_eq!(json!(summary.station_id), info["station_id"]);
        assert_eq!(json!(summary.schema_version), info["schema_version"]);
        assert_eq!((json!(summary.name_ja), json!(summary.name_en)), (info["name"]["ja"].clone(), info["name"]["en"].clone()));
        assert_eq!((summary.raw_floor_count, summary.dedup_floor_count), (4, 3));
        assert_eq!(json!({ "nodes": summary.node_count, "edges": summary.edge_count, "pois": summary.poi_count }), info["counts"]);
        assert!(summary.all_store_aligned_64);

        let by_level = package.floor_glb_location("level-1f-annex".into()).unwrap();
        let by_path = package.glb_location("3d/floors/1f.glb".into()).unwrap();
        assert_eq!((by_level.file_offset, by_level.len, by_level.aligned), (by_path.file_offset, by_path.len, true));
        assert_eq!(package.glb_copy("3d/floors/1f.glb".into()).unwrap().len() as u64, by_path.len);
        let KnzError::Failed { code, .. } = package.floor_glb_location("level-9f".into()).unwrap_err();
        assert_eq!(code, "unknown_level");
    }

    #[test]
    fn fence_and_staged_swap() {
        let package = open(&DemoOptions::v1_1());
        let session = KnzSession::new(package.clone());
        let start = session.fence();
        assert_eq!(start, FenceRecord { package_generation: package.generation(), overlay_revision: 0 });
        let blocked: Value = serde_json::from_str(&session.call("asset.block".into(), json!({ "asset_id": "ev-a" }).to_string()).unwrap()).unwrap();
        assert_eq!(json!({ "package_generation": session.fence().package_generation, "overlay_revision": session.fence().overlay_revision }), blocked["fence"]);
        assert_eq!(session.fence().overlay_revision, 1);

        assert_eq!(session.commit_staged_package(), None);
        assert!(!session.stage_package(package.clone()), "the pinned package is not an update");
        let update = open(&DemoOptions::v1_1());
        assert!(session.stage_package(update.clone()));
        assert_eq!(session.fence().package_generation, package.generation());

        let swapped = session.commit_staged_package().expect("staged package commits");
        assert_eq!(swapped.package_generation, update.generation());
        assert_eq!(swapped, session.fence());
        assert!(swapped.package_generation > start.package_generation);
        assert_eq!(session.commit_staged_package(), None);

        // The traveller's block carried over: step-free now detours by the other elevator.
        let request = json!({ "from": { "node_id": 100 }, "to": { "node_id": 201 }, "profile": "step_free", "now_unix_ms": NOW_MS });
        let route: Value = serde_json::from_str(&session.call("route.plan".into(), request.to_string()).unwrap()).unwrap();
        assert_eq!(route["outcome"], "route");
        let assets: Vec<&str> = route["guidance"]["steps"].as_array().unwrap().iter().filter_map(|s| s["asset_id"].as_str()).collect();
        assert_eq!(assets, ["ev-b"]);
    }
}
