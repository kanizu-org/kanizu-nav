//! Slice 0.1's synthetic two-station world, shared by the integration tests.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use knz_core::routing::{CostTable, RouteSummary, WalkCost};
use knz_core::testkit::sha256_tag;
use knz_core::{Fence, LoadedPackage, OpenOptions};
use knz_scene::testkit::synthetic_world;
use knz_transit::calibration::{validate, Calibration, CalibrationDoc, OpenPackage};
use knz_transit::{DataMode, ValidFace};
use serde_json::Value;

pub const A: &str = "synthetic-transit-a";
pub const B: &str = "synthetic-transit-b";
/// Access nodes by `s`: 25, 45, 65, 85, 105 and 125 m. Car `k` of the 6-car formation stands at node `NODES_BY_K[k]`.
pub const NODES_BY_K: [u32; 6] = [412, 431, 432, 433, 434, 411];

pub fn world() -> &'static BTreeMap<String, Vec<u8>> {
    static FILES: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
    FILES.get_or_init(synthetic_world)
}

pub fn package(id: &str) -> Arc<LoadedPackage> {
    static PACKAGES: OnceLock<BTreeMap<&'static str, Arc<LoadedPackage>>> = OnceLock::new();
    PACKAGES.get_or_init(|| {
        [A, B].into_iter().map(|id| (id, Arc::new(LoadedPackage::from_slice(&world()[&format!("{id}.knznav")], &OpenOptions::default()).unwrap()))).collect()
    })[id]
        .clone()
}

pub fn sha(id: &str) -> String {
    sha256_tag(&world()[&format!("{id}.knznav")]).strip_prefix("sha256:").unwrap().to_owned()
}

pub fn calibration_bytes(id: &str) -> &'static [u8] {
    &world()[&format!("{id}.transit-calibration.v1.json")]
}

pub fn calibration_json(id: &str) -> Value {
    serde_json::from_slice(calibration_bytes(id)).unwrap()
}

pub fn validate_json(id: &str, doc: &Value, mode: DataMode) -> Calibration {
    let pkg = package(id);
    let doc = CalibrationDoc::parse(&serde_json::to_vec(doc).unwrap()).unwrap();
    validate(doc, OpenPackage { package: &pkg, sha256: &sha(id) }, mode).unwrap()
}

/// The fixture calibration of `id`, changed by `edit`, with its only face checked in demo mode.
pub fn face(id: &str, edit: impl FnOnce(&mut Value)) -> ValidFace {
    let mut doc = calibration_json(id);
    edit(&mut doc);
    let calibration = validate_json(id, &doc, DataMode::Demo);
    assert!(calibration.rejected.is_empty(), "{:?}", calibration.rejected);
    calibration.faces.into_iter().next().unwrap()
}

pub const FENCE: Fence = Fence { package_generation: 1, overlay_revision: 0 };

/// A `route.costs` table for the face's access nodes: `seconds[i]` for `face.access[i]`.
pub fn table(face: &ValidFace, seconds: &[Option<f64>]) -> CostTable {
    assert_eq!(seconds.len(), face.access_nodes().len());
    CostTable {
        fence: FENCE,
        rows: face
            .access_nodes()
            .iter()
            .zip(seconds)
            .map(|(&node, s)| WalkCost { node, cost: s.map(|duration_s| RouteSummary { duration_s, distance_m: duration_s * 1.25 }) })
            .collect(),
        stale_overlay: false,
    }
}

/// Seconds per car `k` of the 6-car formation (cars 6 to 1), as access-order seconds.
pub fn by_k(seconds: [f64; 6]) -> Vec<Option<f64>> {
    // Access order is by s (25 m first); k = 0 stands at 125 m.
    (0..6).map(|i| Some(seconds[5 - i])).collect()
}

/// A small deterministic generator for property tests.
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    pub fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}
