//! Synthetic stations, sensor streams and the deterministic replay harness
//! (feature `sim`).
//!
//! Everything here is invented: the station layout, its identifiers, the
//! anchor coordinate (shared with `knz-core`'s testkit), the trains. The
//! same harness replays walks on any package — the benchmark builds its
//! walks from routes on whatever graph it is given.
//!
//! A [`Scenario`] is a ground-truth trajectory plus the sensor events a
//! phone would have produced walking it: PDR steps with length and heading
//! error, 10 Hz barometer readings with noise, ambient drift and injected
//! train-piston waves, and optional radio scans.

use std::cmp::Ordering;
use std::collections::BinaryHeap;
use std::sync::Arc;

use knz_core::package::levels::GroupIdx;
use knz_core::package::{LoadedPackage, OpenOptions, Verify};
use knz_core::routing::graph::{ConnectorKind, NodeIdx};
use knz_core::routing::overlay::GraphOverlayMask;
use knz_core::testkit::{fake_glb, rfc3339, Fixture, GraphAuthor, Rng, ANCHOR, NOW_MS};
use serde_json::{json, Value};

use crate::baro::pressure_at_height;
use crate::engine::PositionEngine;
use crate::radio::{to_lon_lat, BeaconSpec, BleReading, BleScan, RadioObservation};
use crate::topology::{Motion, Topology};
use crate::types::{BaroSample, PdrStep, PositionEstimate};

// --- Synthetic station -----------------------------------------------------------

pub const LEVEL_B2F: (&str, f64) = ("level-b2f", -11.0);
pub const LEVEL_B1F: (&str, f64) = ("level-b1f", -5.5);
pub const LEVEL_1F: (&str, f64) = ("level-1f", 0.0);
pub const LEVEL_2F: (&str, f64) = ("level-2f", 5.5);
pub const LEVELS: [(&str, f64); 4] = [LEVEL_B2F, LEVEL_B1F, LEVEL_1F, LEVEL_2F];

/// External node id on storey `floor` (0 = B2F … 3 = 2F) of corridor A
/// (`y = 0`, `x = 10·i`).
pub fn corridor_a(floor: usize, i: u32) -> u32 {
    (floor as u32 + 1) * 1_000 + i
}

/// Corridor B (`y = 20`, `x = 10·i`).
pub fn corridor_b(floor: usize, i: u32) -> u32 {
    (floor as u32 + 1) * 1_000 + 100 + i
}

/// Connector landing `k` on storey `floor`.
pub fn landing(floor: usize, k: u32) -> u32 {
    (floor as u32 + 1) * 1_000 + 200 + k
}

pub const EV_MAIN: u32 = 1;
pub const EV_SUB: u32 = 2;
pub const STAIRS_B2_B1: u32 = 3;
pub const ESC_B2_B1: u32 = 4;
pub const STAIRS_B1_1F: u32 = 5;
pub const ESC_1F_2F_UP: u32 = 6;
pub const ESC_2F_1F_DOWN: u32 = 7;

/// A four-storey underground station.
///
/// ```text
///          x: 0    10   20   30   40   50   60   70   80   90  100  110  120
///  every    B ──────────────────────────────────────────────────────────── (y = 20)
///  storey   │              │              │              │              │
///           A ──────────────────────────────────────────────────────────── (y = 0)
///
///  EV-main  (60, 10)  B2F ⇄ 1F ⇄ 2F   (three stops, skips B1F)
///  EV-sub   (80, 10)  B1F ⇄ 1F
///  stairs   x = 110   B2F (y 5) ⇄ B1F (y 15)
///  esc ↑    x = 10    B2F (y 5) → B1F (y 15)
///  stairs   x = 90    B1F (y 5) ⇄ 1F (y 15)
///  esc ↑    x = 30    1F (y 5) → 2F (y 15)
///  esc ↓    x = 40    2F (y 15) → 1F (y 5)
/// ```
///
/// B2F corridor A is the platform.
pub fn synthetic_station() -> Fixture {
    let mut g = GraphAuthor::new();
    let wide = json!({ "width_m": 3.0, "indoor": true });
    for (floor, level) in LEVELS.iter().enumerate() {
        let kind = if floor == 0 { "platform" } else { "walk" };
        for i in 0..=12u32 {
            g.node(u64::from(corridor_a(floor, i)), f64::from(i) * 10.0, 0.0, *level, kind);
            g.node(u64::from(corridor_b(floor, i)), f64::from(i) * 10.0, 20.0, *level, "walk");
        }
        for i in 0..12u32 {
            g.edge(u64::from(corridor_a(floor, i)), u64::from(corridor_a(floor, i + 1)), wide.clone());
            g.edge(u64::from(corridor_b(floor, i)), u64::from(corridor_b(floor, i + 1)), wide.clone());
        }
        for i in [0u32, 3, 6, 9, 12] {
            g.edge(u64::from(corridor_a(floor, i)), u64::from(corridor_b(floor, i)), wide.clone());
        }
    }
    // Landings: (connector, storey, x, y, linked corridor node).
    let lands: [(u32, usize, f64, f64, u32); 15] = [
        (EV_MAIN, 0, 60.0, 10.0, corridor_a(0, 6)),
        (EV_MAIN, 2, 60.0, 10.0, corridor_a(2, 6)),
        (EV_MAIN, 3, 60.0, 10.0, corridor_a(3, 6)),
        (EV_SUB, 1, 80.0, 10.0, corridor_a(1, 8)),
        (EV_SUB, 2, 80.0, 10.0, corridor_a(2, 8)),
        (STAIRS_B2_B1, 0, 110.0, 5.0, corridor_a(0, 11)),
        (STAIRS_B2_B1, 1, 110.0, 15.0, corridor_b(1, 11)),
        (ESC_B2_B1, 0, 10.0, 5.0, corridor_a(0, 1)),
        (ESC_B2_B1, 1, 10.0, 15.0, corridor_b(1, 1)),
        (STAIRS_B1_1F, 1, 90.0, 5.0, corridor_a(1, 9)),
        (STAIRS_B1_1F, 2, 90.0, 15.0, corridor_b(2, 9)),
        (ESC_1F_2F_UP, 2, 30.0, 5.0, corridor_a(2, 3)),
        (ESC_1F_2F_UP, 3, 30.0, 15.0, corridor_b(3, 3)),
        (ESC_2F_1F_DOWN, 3, 40.0, 15.0, corridor_b(3, 4)),
        (ESC_2F_1F_DOWN, 2, 40.0, 5.0, corridor_a(2, 4)),
    ];
    for (k, floor, x, y, link) in lands {
        let kind = if k == EV_MAIN || k == EV_SUB { "elevator" } else { "landing" };
        g.node(u64::from(landing(floor, k)), x, y, LEVELS[floor], kind);
        g.edge(u64::from(landing(floor, k)), u64::from(link), wide.clone());
    }
    let id = |floor: usize, k: u32| u64::from(landing(floor, k));
    let cab = |asset: &str| json!({ "connector": "elevator", "asset_id": asset, "width_m": 1.1 });
    g.edge(id(0, EV_MAIN), id(2, EV_MAIN), cab("ev-main"));
    g.edge(id(2, EV_MAIN), id(3, EV_MAIN), cab("ev-main"));
    g.edge(id(1, EV_SUB), id(2, EV_SUB), cab("ev-sub"));
    let stairs = |asset: &str, mid: [f64; 3]| json!({ "connector": "stairs", "step_free": false, "asset_id": asset, "via_m": [mid] });
    g.edge(id(0, STAIRS_B2_B1), id(1, STAIRS_B2_B1), stairs("stairs-south", [110.0, 10.0, -8.25]));
    g.edge(id(1, STAIRS_B1_1F), id(2, STAIRS_B1_1F), stairs("stairs-east", [90.0, 10.0, -2.75]));
    let escalator = |asset: &str| json!({ "connector": "escalator", "step_free": false, "one_way": true, "reversible": true, "asset_id": asset });
    g.edge(id(0, ESC_B2_B1), id(1, ESC_B2_B1), escalator("esc-west"));
    g.edge(id(2, ESC_1F_2F_UP), id(3, ESC_1F_2F_UP), escalator("esc-up"));
    g.edge(id(3, ESC_2F_1F_DOWN), id(2, ESC_2F_1F_DOWN), escalator("esc-down"));

    let pois = vec![
        g.poi("poi-platform-1", json!({ "ja": "1番線", "en": "Track 1" }), "platform", LEVEL_B2F, (40.0, -2.0), u64::from(corridor_a(0, 4))),
        g.poi("poi-platform-2", json!({ "ja": "2番線", "en": "Track 2" }), "platform", LEVEL_B2F, (90.0, -2.0), u64::from(corridor_a(0, 9))),
        g.poi("poi-gate-main", json!({ "ja": "中央改札", "en": "Main Gate" }), "faregate", LEVEL_B1F, (60.0, 22.0), u64::from(corridor_b(1, 6))),
        g.poi("poi-info", json!({ "ja": "案内所", "en": "Information" }), "information", LEVEL_1F, (20.0, 22.0), u64::from(corridor_b(2, 2))),
    ];
    let floors: Vec<Value> = LEVELS
        .iter()
        .enumerate()
        .map(|(i, (id, z))| {
            let short = ["B2F", "B1F", "1F", "2F"][i];
            json!({ "level_id": id, "ordinal": i as i32 - 2, "short_name": short, "name": { "ja": short, "en": short }, "z_m": z, "glb_path": format!("3d/floors/{i}.glb"),
                    "external_codes": { "signage": [short] } })
        })
        .collect();
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-underground",
            "name": { "ja": "模擬地下駅", "en": "Simulated Underground" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": pois }),
        blobs: (0..4).map(|i| (format!("3d/floors/{i}.glb"), fake_glb(256, i as u8))).collect(),
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

pub fn load(fixture: &Fixture) -> Arc<LoadedPackage> {
    Arc::new(LoadedPackage::from_vec(fixture.build(), &OpenOptions { verify: Verify::Full, ..OpenOptions::default() }).expect("synthetic package loads"))
}

/// Dense index of an external node id; panics on a fixture typo.
pub fn node(pkg: &LoadedPackage, id: u32) -> NodeIdx {
    pkg.graph().node_index(id).unwrap_or_else(|| panic!("node {id} not in package"))
}

pub fn group_of(pkg: &LoadedPackage, node: NodeIdx) -> GroupIdx {
    pkg.levels().get(pkg.graph().node_level(node)).group
}

pub fn group_of_level_id(pkg: &LoadedPackage, level_id: &str) -> Option<GroupIdx> {
    pkg.levels().index_of(level_id).map(|l| pkg.levels().get(l).group)
}

/// A single-floor fixture with two parallel corridors `6 m` apart (`y = 0` and
/// `y = 6`, `x = 0..=120`) and cross-links only at `x = 0, 60, 120` (60 m spans
/// with no cross-link) for `G-PARALLEL`.
pub fn synthetic_parallel_corridors() -> Fixture {
    let mut g = GraphAuthor::new();
    let wide = json!({ "width_m": 3.0, "indoor": true });
    for i in 0..=12u32 {
        g.node(u64::from(corridor_a(2, i)), f64::from(i) * 10.0, 0.0, LEVEL_1F, "walk");
        g.node(u64::from(corridor_b(2, i)), f64::from(i) * 10.0, 6.0, LEVEL_1F, "walk");
    }
    for i in 0..12u32 {
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_a(2, i + 1)), wide.clone());
        g.edge(u64::from(corridor_b(2, i)), u64::from(corridor_b(2, i + 1)), wide.clone());
    }
    for i in [0u32, 6, 12] {
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_b(2, i)), wide.clone());
    }
    let floors = vec![json!({
        "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F",
        "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/floors/0.glb",
        "external_codes": { "signage": ["1F"] }
    })];
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-parallel",
            "name": { "ja": "模擬並行通路", "en": "Simulated Parallel Corridors" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic parallel-corridor fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/floors/0.glb".to_owned(), fake_glb(256, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// BLE beacons every 20 m along the parallel-corridor fixture (`y = -1.5` and `y = 7.5`).
pub fn parallel_beacon_grid(pkg: &LoadedPackage) -> Vec<BeaconSpec> {
    let mut specs = Vec::new();
    for i in (0..=12).step_by(2) {
        for (row, y) in [(0, -1.5f32), (1, 7.5)] {
            let [lon, lat] = to_lon_lat(pkg, i as f32 * 10.0, y);
            specs.push(BeaconSpec { id: format!("p-{row}-{i}"), lon, lat, level_id: LEVEL_1F.0.to_owned(), tx_power_dbm: -59.0, path_loss_exponent: 2.2 });
        }
    }
    specs
}

/// Four-storey station whose main elevator stops at all four storeys (`B2F ↔ B1F ↔ 1F ↔ 2F`)
/// for `G-ELEV-MULTI` (4-stop express).
pub fn synthetic_4stop_express() -> Fixture {
    let mut g = GraphAuthor::new();
    let wide = json!({ "width_m": 3.0, "indoor": true });
    for (floor, level) in LEVELS.iter().enumerate() {
        let kind = if floor == 0 { "platform" } else { "walk" };
        for i in 0..=8u32 {
            g.node(u64::from(corridor_a(floor, i)), f64::from(i) * 10.0, 0.0, *level, kind);
        }
        for i in 0..8u32 {
            g.edge(u64::from(corridor_a(floor, i)), u64::from(corridor_a(floor, i + 1)), wide.clone());
        }
        g.node(u64::from(landing(floor, EV_MAIN)), 40.0, 4.0, *level, "elevator");
        g.edge(u64::from(landing(floor, EV_MAIN)), u64::from(corridor_a(floor, 4)), wide.clone());
    }
    let cab = json!({ "connector": "elevator", "asset_id": "ev-express", "width_m": 1.2 });
    for floor in 0..3usize {
        g.edge(u64::from(landing(floor, EV_MAIN)), u64::from(landing(floor + 1, EV_MAIN)), cab.clone());
    }
    let floors: Vec<Value> = LEVELS
        .iter()
        .enumerate()
        .map(|(i, (id, z))| {
            let short = ["B2F", "B1F", "1F", "2F"][i];
            json!({ "level_id": id, "ordinal": i as i32 - 2, "short_name": short, "name": { "ja": short, "en": short }, "z_m": z, "glb_path": format!("3d/floors/{i}.glb"),
                    "external_codes": { "signage": [short] } })
        })
        .collect();
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-4stop-express",
            "name": { "ja": "模擬急行昇降機駅", "en": "Simulated 4-Stop Express" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic 4-stop express fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: (0..4).map(|i| (format!("3d/floors/{i}.glb"), fake_glb(256, i as u8))).collect(),
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Two-storey fixture (`1F`, `2F`) with a staircase running strictly parallel
/// to the lower corridor (same east bearing `90°`, worst case for `G-NOBARO`).
pub fn synthetic_aligned_stairs() -> Fixture {
    let mut g = GraphAuthor::new();
    let wide = json!({ "width_m": 3.0, "indoor": true });
    for i in 0..=10u32 {
        g.node(u64::from(corridor_a(2, i)), f64::from(i) * 10.0, 0.0, LEVEL_1F, "walk");
        g.node(u64::from(corridor_a(3, i)), f64::from(i) * 10.0, 0.0, LEVEL_2F, "walk");
    }
    for i in 0..10u32 {
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_a(2, i + 1)), wide.clone());
        g.edge(u64::from(corridor_a(3, i)), u64::from(corridor_a(3, i + 1)), wide.clone());
    }
    // Aligned stair running due east from 1F x=30 to 2F x=40 (parallel to 1F corridor).
    g.edge(
        u64::from(corridor_a(2, 3)),
        u64::from(corridor_a(3, 4)),
        json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-aligned", "width_m": 2.0 }),
    );
    let floors = vec![
        json!({ "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F", "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/floors/0.glb" }),
        json!({ "level_id": LEVEL_2F.0, "ordinal": 1, "short_name": "2F", "name": { "ja": "2F", "en": "2F" }, "z_m": LEVEL_2F.1, "glb_path": "3d/floors/1.glb" }),
    ];
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-aligned-stairs",
            "name": { "ja": "模擬直線階段", "en": "Simulated Aligned Stairs" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic aligned-stairs fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: (0..2).map(|i| (format!("3d/floors/{i}.glb"), fake_glb(256, i as u8))).collect(),
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Single-floor fixture with unpaid (`y = 0`) and paid (`y = 4`, zone `"paid"`)
/// corridors connected by a fare gate at `x = 20` for `confirm_zone` tests.
pub fn synthetic_gate_zone() -> Fixture {
    let mut g = GraphAuthor::new();
    let unpaid = json!({ "width_m": 3.0, "indoor": true });
    let paid = json!({ "width_m": 3.0, "indoor": true, "fare_zone_id": "paid" });
    let gate = json!({ "width_m": 1.2, "indoor": true, "fare_gate": true });
    for i in 0..=4u32 {
        g.node(u64::from(corridor_a(2, i)), f64::from(i) * 10.0, 0.0, LEVEL_1F, "walk");
        g.node(u64::from(corridor_b(2, i)), f64::from(i) * 10.0, 4.0, LEVEL_1F, "walk");
    }
    for i in 0..4u32 {
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_a(2, i + 1)), unpaid.clone());
        g.edge(u64::from(corridor_b(2, i)), u64::from(corridor_b(2, i + 1)), paid.clone());
    }
    g.edge(u64::from(corridor_a(2, 2)), u64::from(corridor_b(2, 2)), gate);
    let floors = vec![json!({
        "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F",
        "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/floors/0.glb"
    })];
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-gate-zone",
            "name": { "ja": "模擬改札境界", "en": "Simulated Gate Zone" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic gate-zone fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/floors/0.glb".to_owned(), fake_glb(256, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Single-floor fixture for `G-GNSS`: an indoor concourse (`y = 0`,
/// `x = 0..=40`, nodes `corridor_a(2, 0..=4)`) opens at `x = 40` onto an
/// outdoor plaza (`x = 40..=80`, nodes `corridor_a(2, 4..=8)`); an exterior
/// road (`y = 60`, `x = 0..=80`, nodes `corridor_b(2, 0..=8)`) leaves the
/// plaza's far end at `x = 80`.
pub fn synthetic_outdoor_plaza() -> Fixture {
    let mut g = GraphAuthor::new();
    let indoor = json!({ "width_m": 4.0, "indoor": true });
    let outdoor = json!({ "width_m": 8.0, "indoor": false });
    for i in 0..=8u32 {
        g.node(u64::from(corridor_a(2, i)), f64::from(i) * 10.0, 0.0, LEVEL_1F, "walk");
        g.node(u64::from(corridor_b(2, i)), f64::from(i) * 10.0, 60.0, LEVEL_1F, "walk");
    }
    for i in 0..8u32 {
        let attrs = if i < 4 { indoor.clone() } else { outdoor.clone() };
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_a(2, i + 1)), attrs);
        g.edge(u64::from(corridor_b(2, i)), u64::from(corridor_b(2, i + 1)), outdoor.clone());
    }
    g.edge(u64::from(corridor_a(2, 8)), u64::from(corridor_b(2, 8)), outdoor);
    let floors = vec![json!({
        "level_id": LEVEL_1F.0, "ordinal": 0, "short_name": "1F",
        "name": { "ja": "1F", "en": "1F" }, "z_m": LEVEL_1F.1, "glb_path": "3d/floors/0.glb"
    })];
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-outdoor-plaza",
            "name": { "ja": "模擬駅前広場", "en": "Simulated Plaza" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic outdoor-plaza fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: vec![("3d/floors/0.glb".to_owned(), fake_glb(256, 0))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Two-storey fixture (`1F = 0.0 m`, `2F = 4.5 m`) declaring
/// `elevation_source: "estimated"` with both an escalator and an elevator so
/// estimated-height gate widening can be verified when real barometric height
/// (`6.3 m`) diverges from the modeled storey height (`4.5 m`).
pub fn synthetic_estimated_height_station() -> Fixture {
    const EST_1F: (&str, f64) = ("level-1f", 0.0);
    const EST_2F: (&str, f64) = ("level-2f", 4.5);
    let mut g = GraphAuthor::new();
    let wide = json!({ "width_m": 3.0, "indoor": true });
    for i in 0..=8u32 {
        g.node(u64::from(corridor_a(2, i)), f64::from(i) * 10.0, 0.0, EST_1F, "walk");
        g.node(u64::from(corridor_b(3, i)), f64::from(i) * 10.0, 14.0, EST_2F, "walk");
    }
    for i in 0..8u32 {
        g.edge(u64::from(corridor_a(2, i)), u64::from(corridor_a(2, i + 1)), wide.clone());
        g.edge(u64::from(corridor_b(3, i)), u64::from(corridor_b(3, i + 1)), wide.clone());
    }
    // Escalator up at x = 30 (`1F y = 3 -> 2F y = 11`).
    g.node(u64::from(landing(2, ESC_1F_2F_UP)), 30.0, 3.0, EST_1F, "landing");
    g.node(u64::from(landing(3, ESC_1F_2F_UP)), 30.0, 11.0, EST_2F, "landing");
    g.edge(u64::from(corridor_a(2, 3)), u64::from(landing(2, ESC_1F_2F_UP)), wide.clone());
    g.edge(u64::from(landing(3, ESC_1F_2F_UP)), u64::from(corridor_b(3, 3)), wide.clone());
    g.edge(
        u64::from(landing(2, ESC_1F_2F_UP)),
        u64::from(landing(3, ESC_1F_2F_UP)),
        json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "esc-est-up" }),
    );
    // Elevator at x = 60 (`1F y = 4 -> 2F y = 4`, linked to corridor B on 2F).
    g.node(u64::from(landing(2, EV_MAIN)), 60.0, 4.0, EST_1F, "elevator");
    g.node(u64::from(landing(3, EV_MAIN)), 60.0, 4.0, EST_2F, "elevator");
    g.edge(u64::from(corridor_a(2, 6)), u64::from(landing(2, EV_MAIN)), wide.clone());
    g.edge(u64::from(landing(3, EV_MAIN)), u64::from(corridor_b(3, 6)), wide);
    g.edge(
        u64::from(landing(2, EV_MAIN)),
        u64::from(landing(3, EV_MAIN)),
        json!({ "connector": "elevator", "asset_id": "ev-est-main", "width_m": 1.2 }),
    );

    let floors = vec![
        json!({
            "level_id": EST_1F.0, "ordinal": 0, "short_name": "1F",
            "name": { "ja": "1F", "en": "1F" }, "z_m": EST_1F.1,
            "elevation_source": "estimated", "glb_path": "3d/floors/0.glb"
        }),
        json!({
            "level_id": EST_2F.0, "ordinal": 1, "short_name": "2F",
            "name": { "ja": "2F", "en": "2F" }, "z_m": EST_2F.1,
            "elevation_source": "estimated", "glb_path": "3d/floors/1.glb"
        }),
    ];
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": "sim-estimated-height",
            "name": { "ja": "模擬推定階高駅", "en": "Simulated Estimated Height" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "frame": "station-local-tp",
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": ["Synthetic estimated-height fixture generated by knz-position sim"],
        }),
        graph: g.graph("1.1"),
        pois: json!({ "schema_version": "1.1", "pois": [] }),
        blobs: (0..2).map(|i| (format!("3d/floors/{i}.glb"), fake_glb(256, i as u8))).collect(),
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// BLE beacons every 20 m along both corridors of every storey.
pub fn beacon_grid(pkg: &LoadedPackage) -> Vec<BeaconSpec> {
    let mut specs = Vec::new();
    for (floor, (level_id, _)) in LEVELS.iter().enumerate() {
        for i in (0..=12).step_by(2) {
            for (row, y) in [(0, -1.5f32), (1, 21.5)] {
                let [lon, lat] = to_lon_lat(pkg, i as f32 * 10.0, y);
                specs.push(BeaconSpec {
                    id: format!("b{floor}-{row}-{i}"),
                    lon,
                    lat,
                    level_id: (*level_id).to_owned(),
                    tx_power_dbm: -59.0,
                    path_loss_exponent: 2.2,
                });
            }
        }
    }
    specs
}

// --- Sensor simulation --------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SimConfig {
    pub seed: u64,
    pub step_m: f32,
    pub walk_mps: f32,
    /// Multiplicative step-length bias the PDR does not know about.
    pub step_length_bias: f32,
    pub step_length_noise: f32,
    pub heading_bias_deg: f32,
    pub heading_noise_deg: f32,
    /// What the PDR reports as its heading accuracy.
    pub heading_accuracy_deg: f32,
    pub baro_period_ms: i64,
    pub baro_noise_hpa: f32,
    pub drift_hpa_per_min: f32,
    /// Pressure at package height 0.
    pub base_hpa: f32,
    pub elevator_mps: f32,
    pub elevator_door_ms: i64,
    pub escalator_mps: f32,
    /// When true, emit magnetometer-free `yaw_rel_deg` on every step.
    pub emit_gyro: bool,
    /// Constant gyro yaw drift rate (degrees per minute) when `emit_gyro` is true.
    pub gyro_drift_deg_per_min: f32,
    /// Optional timestamp at which the phone switches carry pose (e.g. hand → pocket).
    pub pose_switch_at_ms: Option<i64>,
    /// Carry-pose yaw rotation step applied at `pose_switch_at_ms` (degrees).
    pub pose_switch_offset_deg: f32,
}

impl Default for SimConfig {
    fn default() -> Self {
        Self {
            seed: 7,
            step_m: 0.7,
            walk_mps: 1.3,
            step_length_bias: 0.0,
            step_length_noise: 0.05,
            heading_bias_deg: 0.0,
            heading_noise_deg: 8.0,
            heading_accuracy_deg: 20.0,
            baro_period_ms: 100,
            baro_noise_hpa: 0.02,
            drift_hpa_per_min: 0.03,
            base_hpa: 1_008.0,
            elevator_mps: 1.0,
            elevator_door_ms: 4_000,
            escalator_mps: 0.5,
            emit_gyro: false,
            gyro_drift_deg_per_min: 0.0,
            pose_switch_at_ms: None,
            pose_switch_offset_deg: 90.0,
        }
    }
}

/// A train-piston pressure wave: flat-topped (Tukey, 50 % taper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spike {
    pub start_ms: i64,
    pub duration_ms: i64,
    pub amplitude_hpa: f32,
}

impl Spike {
    pub fn at(&self, t_ms: i64) -> f32 {
        let u = (t_ms - self.start_ms) as f32 / self.duration_ms as f32;
        if !(0.0..=1.0).contains(&u) {
            return 0.0;
        }
        let taper = 0.25;
        let shape = if u < taper {
            0.5 * (1.0 - (std::f32::consts::PI * u / taper).cos())
        } else if u > 1.0 - taper {
            0.5 * (1.0 - (std::f32::consts::PI * (1.0 - u) / taper).cos())
        } else {
            1.0
        };
        self.amplitude_hpa * shape
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TruthSample {
    pub t_ms: i64,
    pub xyz: [f32; 3],
    /// `None` while changing storey.
    pub group: Option<GroupIdx>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transit {
    pub start_ms: i64,
    pub end_ms: i64,
    pub to_group: GroupIdx,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SimEvent {
    Baro(BaroSample),
    Step(PdrStep),
    Radio(RadioObservation),
    Ble(BleScan),
}

impl SimEvent {
    pub fn t_ms(&self) -> i64 {
        match self {
            Self::Baro(b) => b.timestamp_ms,
            Self::Step(s) => s.timestamp_ms,
            Self::Radio(r) => r.timestamp_ms,
            Self::Ble(b) => b.timestamp_ms,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Scenario {
    pub start_node: NodeIdx,
    pub start_hpa: f32,
    pub events: Vec<SimEvent>,
    pub truth: Vec<TruthSample>,
    pub transits: Vec<Transit>,
    pub spikes: Vec<Spike>,
    pub duration_ms: i64,
}

impl Scenario {
    /// Truth at `t_ms` (the latest sample not after it).
    pub fn truth_at(&self, t_ms: i64) -> TruthSample {
        let i = self.truth.partition_point(|s| s.t_ms <= t_ms);
        self.truth[i.saturating_sub(1)]
    }
}

fn gaussian(rng: &mut Rng) -> f32 {
    let (u1, u2) = (rng.unit().max(1e-12), rng.unit());
    ((-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos()) as f32
}

/// A location-bound HVAC pressure offset ramping smoothly when entered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HvacZone {
    pub xy: [f32; 2],
    pub radius_m: f32,
    /// Pressure offset in hPa (negative = lower pressure = higher apparent altitude).
    pub offset_hpa: f32,
    pub ramp_ms: i64,
}

/// Builds a ground-truth walk leg by leg, then renders its sensor stream.
pub struct ScenarioBuilder<'a> {
    pkg: &'a LoadedPackage,
    pub config: SimConfig,
    rng: Rng,
    t_ms: i64,
    xyz: [f32; 3],
    group: GroupIdx,
    start_node: NodeIdx,
    truth: Vec<TruthSample>,
    steps: Vec<PdrStep>,
    transits: Vec<Transit>,
    spikes: Vec<Spike>,
    hvac: Vec<HvacZone>,
    baro_gaps: Vec<(i64, i64)>,
    phone_dz: Vec<(i64, f32)>,
    mag_anomalies: Vec<([f32; 2], f32, f32)>,
    gyro_zero_deg: f32,
    pose_switched: bool,
    extra: Vec<SimEvent>,
    to_next_step: f32,
}

impl<'a> ScenarioBuilder<'a> {
    pub fn new(pkg: &'a LoadedPackage, config: SimConfig, start: NodeIdx) -> Self {
        let xyz = pkg.graph().node_xyz(start);
        let group = group_of(pkg, start);
        let mut rng = Rng::new(config.seed);
        let gyro_zero_deg = if config.emit_gyro { (rng.unit() as f32) * 360.0 - 180.0 } else { 0.0 };
        let mut this = Self {
            pkg,
            config,
            rng,
            t_ms: 0,
            xyz,
            group,
            start_node: start,
            truth: Vec::new(),
            steps: Vec::new(),
            transits: Vec::new(),
            spikes: Vec::new(),
            hvac: Vec::new(),
            baro_gaps: Vec::new(),
            phone_dz: Vec::new(),
            mag_anomalies: Vec::new(),
            gyro_zero_deg,
            pose_switched: false,
            extra: Vec::new(),
            to_next_step: config.step_m,
        };
        this.truth.push(TruthSample { t_ms: 0, xyz, group: Some(group) });
        this
    }

    /// Arbitrary gyro reference zero chosen for this scenario (when `emit_gyro` is true).
    pub fn gyro_zero_deg(&self) -> f32 {
        self.gyro_zero_deg
    }

    pub fn mag_anomaly(&mut self, xy: [f32; 2], radius_m: f32, delta_deg: f32) -> &mut Self {
        self.mag_anomalies.push((xy, radius_m, delta_deg));
        self
    }

    fn make_step(&mut self, at: i64, pos: [f32; 3], length: f32, true_heading_deg: f32) -> PdrStep {
        let cfg = self.config;
        let anomaly: f32 = self.mag_anomalies.iter().filter(|&&(xy, r, _)| (pos[0] - xy[0]).hypot(pos[1] - xy[1]) <= r).map(|&(_, _, deg)| deg).sum();
        let just_switched = !self.pose_switched && cfg.pose_switch_at_ms.is_some_and(|sw| at >= sw);
        if just_switched {
            self.pose_switched = true;
        }
        let pose_off = if self.pose_switched { cfg.pose_switch_offset_deg } else { 0.0 };
        let heading_deg = (true_heading_deg + cfg.heading_bias_deg + anomaly + pose_off + cfg.heading_noise_deg * gaussian(&mut self.rng)).rem_euclid(360.0);
        let yaw_rel_deg = cfg.emit_gyro.then(|| {
            let drift = cfg.gyro_drift_deg_per_min * at as f32 / 60_000.0;
            (true_heading_deg - self.gyro_zero_deg + drift + pose_off + 1.0 * gaussian(&mut self.rng)).rem_euclid(360.0)
        });
        PdrStep {
            timestamp_ms: at,
            step_length_m: length,
            heading_deg,
            heading_accuracy_deg: cfg.heading_accuracy_deg,
            yaw_rel_deg,
            pose_changed: just_switched,
            heading_true: false,
            mag_field_ut: None,
        }
    }

    pub fn now_ms(&self) -> i64 {
        self.t_ms
    }

    pub fn position(&self) -> [f32; 3] {
        self.xyz
    }

    fn sample(&mut self, group: Option<GroupIdx>) {
        self.truth.push(TruthSample { t_ms: self.t_ms, xyz: self.xyz, group });
    }

    pub fn wait(&mut self, ms: i64) -> &mut Self {
        let end = self.t_ms + ms;
        while self.t_ms < end {
            self.t_ms = (self.t_ms + 100).min(end);
            self.sample(Some(self.group));
        }
        self
    }

    /// Walks a straight line to `to`; `transit` marks a storey change (stairs).
    fn walk_line(&mut self, to: [f32; 3], to_group: GroupIdx) {
        let from = self.xyz;
        let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        let transit = to_group != self.group;
        if len < 1e-3 {
            self.group = to_group;
            return;
        }
        let start = self.t_ms;
        // Stairs are slower than flat floor.
        let speed = if transit { self.config.walk_mps * 0.55 } else { self.config.walk_mps };
        let duration = (len / speed * 1_000.0) as i64;
        let heading = dx.atan2(dy).to_degrees();
        let horizontal = dx.hypot(dy) > 0.2;
        let mut walked = 0.0f32;
        let tick = 50i64;
        let mut t = 0i64;
        while t < duration {
            t = (t + tick).min(duration);
            let f = t as f32 / duration as f32;
            let now = f * len;
            let mut moved = now - walked;
            walked = now;
            while horizontal && moved >= self.to_next_step {
                moved -= self.to_next_step;
                let at = start + t;
                let cfg = self.config;
                let length = cfg.step_m * (1.0 + cfg.step_length_bias) * (1.0 + cfg.step_length_noise * gaussian(&mut self.rng));
                let pos = [from[0] + dx * f, from[1] + dy * f, from[2] + dz * f];
                let step = self.make_step(at, pos, length, heading);
                self.steps.push(step);
                self.to_next_step = cfg.step_m;
            }
            self.to_next_step -= moved;
            if t % 100 == 0 || t == duration {
                self.t_ms = start + t;
                self.xyz = [from[0] + dx * f, from[1] + dy * f, from[2] + dz * f];
                self.sample(if transit { None } else { Some(self.group) });
            }
        }
        self.t_ms = start + duration;
        self.xyz = to;
        if transit {
            self.transits.push(Transit { start_ms: start, end_ms: self.t_ms, to_group });
            self.group = to_group;
            self.sample(Some(to_group));
        }
    }

    /// Walks graph nodes in order (stairs between storeys included).
    pub fn walk_nodes(&mut self, nodes: &[NodeIdx]) -> &mut Self {
        for &n in nodes {
            let to = self.pkg.graph().node_xyz(n);
            self.walk_line(to, group_of(self.pkg, n));
        }
        self
    }

    pub fn walk_ids(&mut self, ids: &[u32]) -> &mut Self {
        let nodes: Vec<NodeIdx> = ids.iter().map(|&id| node(self.pkg, id)).collect();
        self.walk_nodes(&nodes)
    }

    /// Rides an elevator or escalator to `to` without a step.
    pub fn ride_to(&mut self, to: NodeIdx, kind: ConnectorKind) -> &mut Self {
        let target = self.pkg.graph().node_xyz(to);
        let to_group = group_of(self.pkg, to);
        let from = self.xyz;
        let (dx, dy, dz) = (target[0] - from[0], target[1] - from[1], target[2] - from[2]);
        let start = self.t_ms;
        let duration = match kind {
            ConnectorKind::Elevator => {
                self.wait(self.config.elevator_door_ms);
                (dz.abs() / self.config.elevator_mps * 1_000.0) as i64 + 2_000
            }
            _ => ((dx * dx + dy * dy + dz * dz).sqrt() / self.config.escalator_mps * 1_000.0) as i64,
        }
        .max(100);
        let ride_start = self.t_ms;
        let mut t = 0;
        while t < duration {
            t = (t + 100).min(duration);
            // Smoothstep: cars and escalators accelerate.
            let u = t as f32 / duration as f32;
            let f = u * u * (3.0 - 2.0 * u);
            self.t_ms = ride_start + t;
            self.xyz = [from[0] + dx * f, from[1] + dy * f, from[2] + dz * f];
            self.sample(None);
        }
        self.xyz = target;
        self.group = to_group;
        if kind == ConnectorKind::Elevator {
            self.wait(self.config.elevator_door_ms / 2);
        }
        self.transits.push(Transit { start_ms: start, end_ms: self.t_ms, to_group });
        self
    }

    pub fn ride_id(&mut self, id: u32, kind: ConnectorKind) -> &mut Self {
        let n = node(self.pkg, id);
        self.ride_to(n, kind)
    }

    /// Walks up or down a running escalator to `to`, emitting 0.4 m steps.
    pub fn ride_escalator_walking(&mut self, to: NodeIdx) -> &mut Self {
        let target = self.pkg.graph().node_xyz(to);
        let to_group = group_of(self.pkg, to);
        let from = self.xyz;
        let (dx, dy, dz) = (target[0] - from[0], target[1] - from[1], target[2] - from[2]);
        let len = (dx * dx + dy * dy + dz * dz).sqrt();
        let start = self.t_ms;
        let speed = self.config.escalator_mps + 0.55;
        let duration = ((len / speed) * 1_000.0) as i64;
        let heading = dx.atan2(dy).to_degrees();
        let step_interval_ms = 550i64;
        let mut next_step = step_interval_ms;
        let mut t = 0i64;
        while t < duration {
            t = (t + 50).min(duration);
            let u = t as f32 / duration.max(1) as f32;
            self.t_ms = start + t;
            self.xyz = [from[0] + dx * u, from[1] + dy * u, from[2] + dz * u];
            if t >= next_step {
                next_step += step_interval_ms;
                let cfg = self.config;
                let length = 0.4 * (1.0 + cfg.step_length_noise * gaussian(&mut self.rng));
                let step = self.make_step(self.t_ms, self.xyz, length, heading);
                self.steps.push(step);
            }
            if t % 100 == 0 || t == duration {
                self.sample(None);
            }
        }
        self.xyz = target;
        self.group = to_group;
        self.sample(Some(to_group));
        self.transits.push(Transit { start_ms: start, end_ms: self.t_ms, to_group });
        self
    }

    pub fn ride_escalator_walking_id(&mut self, id: u32) -> &mut Self {
        let n = node(self.pkg, id);
        self.ride_escalator_walking(n)
    }

    pub fn hvac(&mut self, xy: [f32; 2], radius_m: f32, offset_hpa: f32, ramp_ms: i64) -> &mut Self {
        self.hvac.push(HvacZone { xy, radius_m, offset_hpa, ramp_ms: ramp_ms.max(1) });
        self
    }

    pub fn baro_gap(&mut self, from_ms: i64, to_ms: i64) -> &mut Self {
        self.baro_gaps.push((from_ms, to_ms));
        self
    }

    pub fn phone_dz(&mut self, at_ms: i64, dz_m: f32) -> &mut Self {
        self.phone_dz.push((at_ms, dz_m));
        self
    }

    pub fn spike(&mut self, start_ms: i64, duration_ms: i64, amplitude_hpa: f32) -> &mut Self {
        self.spikes.push(Spike { start_ms, duration_ms, amplitude_hpa });
        self
    }

    /// Trains through `[from_ms, to_ms)` every `every_ms`: amplitudes
    /// `±0.8…2.5 hPa`, durations `1…4 s`, every third one a back-to-back
    /// double of independent sign. Returns the number of waves injected.
    pub fn trains(&mut self, from_ms: i64, to_ms: i64, every_ms: i64) -> usize {
        let before = self.spikes.len();
        let mut t = from_ms;
        let mut n = 0;
        while t < to_ms {
            let duration = 1_000 + self.rng.below(3_001) as i64;
            let amplitude = (0.8 + 1.7 * self.rng.unit() as f32) * if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            self.spikes.push(Spike { start_ms: t, duration_ms: duration, amplitude_hpa: amplitude });
            if n % 3 == 2 {
                let gap = self.rng.below(501) as i64;
                let second = 1_000 + self.rng.below(3_001) as i64;
                let amplitude = (0.8 + 1.7 * self.rng.unit() as f32) * if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                self.spikes.push(Spike { start_ms: t + duration + gap, duration_ms: second, amplitude_hpa: amplitude });
            }
            n += 1;
            t += every_ms;
        }
        self.spikes.len() - before
    }

    /// Sub-gate & moderate train-piston waves (`±0.15…0.80 hPa`, `1…4 s`, every
    /// third a back-to-back double) for `G-PISTON-SUB`.
    pub fn trains_sub(&mut self, from_ms: i64, to_ms: i64, every_ms: i64) -> usize {
        let before = self.spikes.len();
        let mut t = from_ms;
        let mut n = 0;
        while t < to_ms {
            let duration = 1_000 + self.rng.below(3_001) as i64;
            let amplitude = (0.15 + 0.65 * self.rng.unit() as f32) * if self.rng.chance(0.5) { 1.0 } else { -1.0 };
            self.spikes.push(Spike { start_ms: t, duration_ms: duration, amplitude_hpa: amplitude });
            if n % 3 == 2 {
                let gap = self.rng.below(501) as i64;
                let second = 1_000 + self.rng.below(3_001) as i64;
                let amplitude = (0.15 + 0.65 * self.rng.unit() as f32) * if self.rng.chance(0.5) { 1.0 } else { -1.0 };
                self.spikes.push(Spike { start_ms: t + duration + gap, duration_ms: second, amplitude_hpa: amplitude });
            }
            n += 1;
            t += every_ms;
        }
        self.spikes.len() - before
    }

    pub fn event(&mut self, event: SimEvent) -> &mut Self {
        self.extra.push(event);
        self
    }

    /// BLE scans every `every_ms` over `[from_ms, to_ms)` from the truth
    /// position, with log-normal shadowing (`noise_db` 1-sigma).
    pub fn ble_scans(&mut self, beacons: &[BeaconSpec], from_ms: i64, to_ms: i64, every_ms: i64, noise_db: f32) {
        let placed: Vec<([f32; 2], GroupIdx, &BeaconSpec)> =
            beacons.iter().filter_map(|b| Some((crate::radio::to_xy(self.pkg, b.lon, b.lat), group_of_level_id(self.pkg, &b.level_id)?, b))).collect();
        let mut t = from_ms;
        while t < to_ms.min(self.t_ms) {
            let truth = {
                let i = self.truth.partition_point(|s| s.t_ms <= t);
                self.truth[i.saturating_sub(1)]
            };
            let mut readings = Vec::new();
            for (xy, group, spec) in &placed {
                if truth.group != Some(*group) {
                    continue;
                }
                let d = (xy[0] - truth.xyz[0]).hypot(xy[1] - truth.xyz[1]).max(0.5);
                if d > 30.0 {
                    continue;
                }
                let rssi = spec.tx_power_dbm - 10.0 * spec.path_loss_exponent * d.log10() + noise_db * gaussian(&mut self.rng);
                readings.push(BleReading { id: spec.id.clone(), rssi_dbm: rssi });
            }
            if !readings.is_empty() {
                self.extra.push(SimEvent::Ble(BleScan { timestamp_ms: t, readings }));
            }
            t += every_ms;
        }
    }

    /// Renders the barometer stream and merges every event in time order.
    pub fn finish(&mut self) -> Scenario {
        let cfg = self.config;
        let mut events: Vec<SimEvent> = Vec::new();
        let end = self.t_ms;
        let mut hvac_entered: Vec<Option<i64>> = vec![None; self.hvac.len()];
        let mut t = 0;
        let mut i = 0;
        while t <= end {
            while i + 1 < self.truth.len() && self.truth[i + 1].t_ms <= t {
                i += 1;
            }
            let pos = self.truth[i].xyz;
            let mut hvac_offset = 0.0f32;
            for (z, entered) in self.hvac.iter().zip(&mut hvac_entered) {
                let inside = (pos[0] - z.xy[0]).hypot(pos[1] - z.xy[1]) <= z.radius_m;
                if inside {
                    let start = *entered.get_or_insert(t);
                    let frac = ((t - start) as f32 / z.ramp_ms as f32).clamp(0.0, 1.0);
                    hvac_offset += z.offset_hpa * frac;
                } else {
                    *entered = None;
                }
            }
            if !self.baro_gaps.iter().any(|&(from, to)| t >= from && t < to) {
                let dz_phone: f32 = self.phone_dz.iter().filter(|&&(at, _)| at <= t).map(|&(_, dz)| dz).sum();
                let z = pos[2] + dz_phone;
                let drift = cfg.drift_hpa_per_min * t as f32 / 60_000.0;
                let spike: f32 = self.spikes.iter().map(|s| s.at(t)).sum();
                let p = pressure_at_height(cfg.base_hpa, z) + drift + spike + hvac_offset + cfg.baro_noise_hpa * gaussian(&mut self.rng);
                events.push(SimEvent::Baro(BaroSample { timestamp_ms: t, pressure_hpa: p }));
            }
            t += cfg.baro_period_ms;
        }
        events.extend(self.steps.iter().copied().map(SimEvent::Step));
        events.extend(self.extra.iter().cloned());
        events.sort_by_key(SimEvent::t_ms);
        Scenario {
            start_node: self.start_node,
            start_hpa: pressure_at_height(cfg.base_hpa, self.truth[0].xyz[2]),
            events,
            truth: self.truth.clone(),
            transits: self.transits.clone(),
            spikes: self.spikes.clone(),
            duration_ms: end,
        }
    }
}

/// A multi-storey walk along a route on any package: walk flat and stair
/// hops, ride elevators and escalators, with trains throughout.
pub fn route_walk(pkg: &LoadedPackage, topo: &Topology, route: &knz_core::routing::Route, config: SimConfig, lead_in_ms: i64, train_every_ms: i64) -> Scenario {
    let mut b = ScenarioBuilder::new(pkg, config, route.origin);
    b.wait(lead_in_ms);
    let graph = pkg.graph();
    for hop in &route.hops {
        let to = hop.to;
        match topo.motion(hop.edge) {
            Motion::Flat | Motion::Climb => {
                // Follow `via` so stairs climb along their flight.
                let mut via: Vec<[f32; 3]> = graph.edge_via_xyz(hop.edge).to_vec();
                if hop.reversed {
                    via.reverse();
                }
                for p in via {
                    b.walk_line(p, group_of(pkg, hop.from));
                }
                b.walk_line(graph.node_xyz(to), group_of(pkg, to));
            }
            Motion::Ride => {
                let kind = graph.edge(hop.edge).connector.unwrap_or(ConnectorKind::Escalator);
                b.ride_to(to, if kind == ConnectorKind::Elevator { ConnectorKind::Elevator } else { ConnectorKind::Escalator });
            }
        }
    }
    b.wait(5_000);
    let end = b.now_ms();
    b.trains(lead_in_ms / 4, end, train_every_ms);
    b.finish()
}

// --- Replay ----------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReplayMetrics {
    pub ticks: usize,
    /// Reported storey changes to a storey the traveller is not on, is not
    /// heading to, and has not been on within the last [`SETTLE_MS`] (a
    /// late report of a storey just passed through is latency, not a jump).
    pub false_floor_jumps: u32,
    pub true_floor_changes: u32,
    /// Fraction of settled ticks (not changing storey, not within the
    /// settle window after arriving) on which the reported storey is right.
    pub floor_accuracy: f32,
    pub settled_ticks: usize,
    pub rmse_m: f32,
    pub max_error_m: f32,
    /// Per completed storey change: reported-storey latency after arrival.
    pub transition_latency_ms: Vec<i64>,
    /// Storey changes never reported (storeys merely passed through between
    /// back-to-back flights or rides are exempt).
    pub missed_transitions: u32,
    pub spikes_injected: usize,
    pub spikes_rejected: u32,
    /// `(t_ms, storey)` each time the reported storey changed.
    pub floor_trace: Vec<(i64, GroupIdx)>,
    /// Consecutive same-floor estimates whose graph walking distance exceeded
    /// `1.6 m/s * dt * 1.5 + 4 m` without `relocated == true`.
    pub teleports: u32,
    pub estimates: usize,
}

/// Bounded shortest walking distance on flat edges between two nodes (for teleport detection).
fn flat_walk_dist(pkg: &LoadedPackage, topo: &Topology, from: NodeIdx, to: NodeIdx, max_dist: f32) -> Option<f32> {
    if from == to {
        return Some(0.0);
    }
    #[derive(Clone, Copy, PartialEq)]
    struct Item(f32, NodeIdx);
    impl Eq for Item {}
    impl Ord for Item {
        fn cmp(&self, other: &Self) -> Ordering {
            other.0.total_cmp(&self.0).then_with(|| other.1.cmp(&self.1))
        }
    }
    impl PartialOrd for Item {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }
    let mut dist = vec![f32::INFINITY; pkg.graph().node_count()];
    let mut heap = BinaryHeap::new();
    dist[from as usize] = 0.0;
    heap.push(Item(0.0, from));
    while let Some(Item(d, u)) = heap.pop() {
        if u == to {
            return Some(d);
        }
        if d > dist[u as usize] || d > max_dist {
            continue;
        }
        for &(edge, v) in topo.incident(u) {
            if topo.motion(edge) != Motion::Flat {
                continue;
            }
            let nd = d + topo.hlen[edge as usize];
            if nd <= max_dist && nd < dist[v as usize] {
                dist[v as usize] = nd;
                heap.push(Item(nd, v));
            }
        }
    }
    None
}

/// Settle window after an arrival during which the old storey is still tolerated.
pub const SETTLE_MS: i64 = 8_000;

/// Replays `scenario` tick by tick. The engine is first fixed with a sign
/// scan at the start node (Tier 0, which also calibrates the barometer).
/// `run` executes one tick's work and may time it; tests pass `|work| work()`.
pub fn replay(
    engine: &mut PositionEngine,
    mask: &GraphOverlayMask,
    scenario: &Scenario,
    tick_ms: i64,
    run: impl FnMut(&mut dyn FnMut() -> Option<PositionEstimate>) -> Option<PositionEstimate>,
    inspect: impl FnMut(&PositionEngine, &PositionEstimate),
) -> ReplayMetrics {
    replay_with_update_timer(engine, mask, scenario, tick_ms, run, |work| work(), inspect)
}

/// Like [`replay`], but also wraps each individual sensor update (`on_barometer`,
/// `on_step`, `on_radio`, `on_ble_scan`) in `run_update` so benchmarks can
/// measure per-update p95 latency directly.
pub fn replay_with_update_timer(
    engine: &mut PositionEngine,
    mask: &GraphOverlayMask,
    scenario: &Scenario,
    tick_ms: i64,
    mut run: impl FnMut(&mut dyn FnMut() -> Option<PositionEstimate>) -> Option<PositionEstimate>,
    mut run_update: impl FnMut(&mut dyn FnMut() -> Option<PositionEstimate>) -> Option<PositionEstimate>,
    mut inspect: impl FnMut(&PositionEngine, &PositionEstimate),
) -> ReplayMetrics {
    let pkg = engine.package().clone();
    let graph = pkg.graph();
    let topo = Topology::build(graph, pkg.levels());
    let start_id = graph.node_id(scenario.start_node);
    engine.scan_anchor(mask, &format!("node:{start_id}"), 0, Some(scenario.start_hpa)).expect("start node resolves");

    let mut m = ReplayMetrics { spikes_injected: scenario.spikes.len(), ..ReplayMetrics::default() };
    let mut reported: Option<GroupIdx> = Some(group_of(&pkg, scenario.start_node));
    let mut prev_est: Option<(i64, [f32; 3], NodeIdx, GroupIdx)> = None;
    let (mut sq, mut correct) = (0.0f64, 0usize);
    let mut next = 0usize;
    let mut t = tick_ms;
    while t <= scenario.duration_ms + tick_ms {
        let lo = next;
        while next < scenario.events.len() && scenario.events[next].t_ms() < t {
            next += 1;
        }
        let batch = &scenario.events[lo..next];
        let estimate = {
            let mut work = || {
                let mut last: Option<PositionEstimate> = None;
                let mut relocated = false;
                for event in batch {
                    let out = {
                        let mut one = || match event {
                            SimEvent::Baro(b) => engine.on_barometer(mask, *b),
                            SimEvent::Step(s) => engine.on_step(mask, *s),
                            SimEvent::Radio(r) => engine.on_radio(mask, r),
                            SimEvent::Ble(scan) => engine.on_ble_scan(mask, scan),
                        };
                        run_update(&mut one)
                    };
                    if let Some(est) = out {
                        relocated |= est.relocated;
                        last = Some(est);
                    }
                }
                if let Some(est) = &mut last {
                    est.relocated |= relocated;
                }
                last
            };
            run(&mut work)
        };
        m.ticks += 1;
        let Some(estimate) = estimate else {
            t += tick_ms;
            continue;
        };
        m.estimates += 1;
        inspect(engine, &estimate);
        let now = estimate.timestamp_ms;
        let truth = scenario.truth_at(now);
        let group = group_of_level_id(&pkg, &estimate.level_id);
        if let (Some((pt, pxyz, pnode, pg)), Some(g), Some(cnode)) = (prev_est, group, graph.node_index(estimate.node_id)) {
            if pg == g && !estimate.relocated {
                let dt_s = (now.saturating_sub(pt) as f32 / 1_000.0).max(0.0);
                let budget = 1.6 * dt_s * 1.5 + 4.0;
                let euclid = (estimate.xyz[0] - pxyz[0]).hypot(estimate.xyz[1] - pxyz[1]);
                if euclid > budget {
                    m.teleports += 1;
                } else if euclid > 3.0 && flat_walk_dist(&pkg, &topo, pnode, cnode, budget + 10.0).is_none_or(|d| d > budget + 10.0) {
                    // Nodes on separate parallel corridors (euclid > 3 m, graph walk > budget).
                    m.teleports += 1;
                }
            }
        }
        if let (Some(g), Some(cnode)) = (group, graph.node_index(estimate.node_id)) {
            prev_est = Some((now, estimate.xyz, cnode, g));
        }
        if group != reported {
            if let Some(g) = group {
                m.floor_trace.push((now, g));
                let heading_there = scenario.transits.iter().any(|tr| tr.to_group == g && now >= tr.start_ms - 2_000 && now <= tr.end_ms + SETTLE_MS);
                let from = scenario.truth.partition_point(|s| s.t_ms < now - SETTLE_MS);
                let recently_there = scenario.truth[from..].iter().take_while(|s| s.t_ms <= now).any(|s| s.group == Some(g));
                if truth.group == Some(g) || heading_there || recently_there {
                    m.true_floor_changes += 1;
                } else {
                    m.false_floor_jumps += 1;
                }
            }
            reported = group;
        }
        let settling = scenario.transits.iter().any(|tr| now >= tr.start_ms && now <= tr.end_ms + SETTLE_MS);
        if truth.group.is_some() && !settling {
            m.settled_ticks += 1;
            correct += usize::from(group == truth.group);
            let err = f64::from((estimate.xyz[0] - truth.xyz[0]).hypot(estimate.xyz[1] - truth.xyz[1]));
            sq += err * err;
            m.max_error_m = m.max_error_m.max(err as f32);
        }
        t += tick_ms;
    }
    for (i, tr) in scenario.transits.iter().enumerate() {
        // A storey passed through between back-to-back flights or rides
        // need not be reported; the next arrival is what counts.
        let pass_through = scenario.transits.get(i + 1).is_some_and(|next| next.start_ms - tr.end_ms < SETTLE_MS);
        match m.floor_trace.iter().find(|&&(at, g)| g == tr.to_group && at >= tr.start_ms - 2_000) {
            Some(&(at, _)) => m.transition_latency_ms.push((at - tr.end_ms).max(0)),
            None if pass_through => {}
            None => m.missed_transitions += 1,
        }
    }
    m.floor_accuracy = if m.settled_ticks > 0 { correct as f32 / m.settled_ticks as f32 } else { 1.0 };
    m.rmse_m = if m.settled_ticks > 0 { (sq / m.settled_ticks as f64).sqrt() as f32 } else { 0.0 };
    m.spikes_rejected = engine.stats().spikes_rejected;
    m
}
