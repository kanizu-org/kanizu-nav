//! Synthetic `.knznav` fixtures.
//!
//! Everything here is invented: station layout, names, identifiers and the
//! anchor coordinate. Tests, the benchmark's self-test and downstream FFI
//! tests build packages from this module instead of shipping binary
//! fixtures, so no real station data ever enters the repository.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::package::content_hash_of;

/// Anchor of every synthetic station. Deliberately nowhere near a railway.
pub const ANCHOR: (f64, f64, f64) = (10.0, 45.0, 0.0);

/// A fixed "now" for tests: 2030-01-01T00:00:00Z.
pub const NOW_MS: i64 = 1_893_456_000_000;

pub fn sha256_tag(bytes: &[u8]) -> String {
    let mut tag = String::from("sha256:");
    for byte in Sha256::digest(bytes) {
        tag.push_str(&format!("{byte:02x}"));
    }
    tag
}

/// RFC 3339 UTC timestamp with milliseconds for a Unix-millisecond instant.
pub fn rfc3339(unix_ms: i64) -> String {
    let (secs, millis) = (unix_ms.div_euclid(1_000), unix_ms.rem_euclid(1_000));
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (proleptic Gregorian).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z", rem / 3_600, rem % 3_600 / 60, rem % 60)
}

/// A minimal structurally valid GLB (header + JSON chunk) of at least `min_len` bytes.
pub fn fake_glb(min_len: usize, seed: u8) -> Vec<u8> {
    let mut json = br#"{"asset":{"version":"2.0","generator":"knz-core testkit"}}"#.to_vec();
    let target = min_len.saturating_sub(20).max(json.len());
    json.resize(target.next_multiple_of(4), b' ');
    let mut glb = Vec::with_capacity(20 + json.len());
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&((20 + json.len()) as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json);
    // Make each mesh's bytes distinct so slices can be told apart.
    let last = glb.len() - 1;
    glb[last] = b' ' + (seed % 64);
    glb
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    Store,
    Deflate,
}

/// One archive member with every header field under the caller's control,
/// for building hostile archives.
#[derive(Debug, Clone)]
pub struct RawEntry {
    pub name: Vec<u8>,
    /// Name written to the local header; defaults to `name`.
    pub local_name: Option<Vec<u8>>,
    pub method: u16,
    pub flags: u16,
    pub payload: Vec<u8>,
    pub declared_uncompressed: u64,
    pub crc32: u32,
}

struct CentralRecord {
    entry: RawEntry,
    header_offset: u64,
}

/// A small ZIP writer: STORE / DEFLATE, optional 64-byte payload alignment,
/// optional Zip64 records.
#[derive(Default)]
pub struct ZipWriter {
    buf: Vec<u8>,
    central: Vec<CentralRecord>,
    align: Option<u64>,
}

impl ZipWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Pads local headers so every STORE payload starts on an `alignment`-byte offset.
    pub fn align_store(mut self, alignment: u64) -> Self {
        self.align = Some(alignment);
        self
    }

    /// Inserts `count` filler bytes before the next local header.
    pub fn pad(&mut self, count: usize) {
        self.buf.resize(self.buf.len() + count, 0);
    }

    pub fn add(&mut self, name: &str, data: &[u8], compression: Compression) {
        let (method, payload) = match compression {
            Compression::Store => (0, data.to_vec()),
            Compression::Deflate => (8, miniz_oxide::deflate::compress_to_vec(data, 6)),
        };
        self.add_raw(RawEntry {
            name: name.as_bytes().to_vec(),
            local_name: None,
            method,
            flags: 0,
            payload,
            declared_uncompressed: data.len() as u64,
            crc32: crate::crc32::hash(data),
        });
    }

    pub fn add_raw(&mut self, entry: RawEntry) {
        let local_name = entry.local_name.clone().unwrap_or_else(|| entry.name.clone());
        let header_offset = self.buf.len() as u64;
        let extra_len = match self.align {
            Some(alignment) if entry.method == 0 => {
                let unpadded = header_offset + 30 + local_name.len() as u64;
                ((alignment - unpadded % alignment) % alignment) as u16
            }
            _ => 0,
        };
        self.buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&20u16.to_le_bytes());
        self.buf.extend_from_slice(&entry.flags.to_le_bytes());
        self.buf.extend_from_slice(&entry.method.to_le_bytes());
        self.buf.extend_from_slice(&[0; 4]);
        self.buf.extend_from_slice(&entry.crc32.to_le_bytes());
        self.buf.extend_from_slice(&(entry.payload.len() as u32).to_le_bytes());
        self.buf.extend_from_slice(&(entry.declared_uncompressed.min(u64::from(u32::MAX)) as u32).to_le_bytes());
        self.buf.extend_from_slice(&(local_name.len() as u16).to_le_bytes());
        self.buf.extend_from_slice(&extra_len.to_le_bytes());
        self.buf.extend_from_slice(&local_name);
        self.buf.resize(self.buf.len() + extra_len as usize, 0);
        self.buf.extend_from_slice(&entry.payload);
        self.central.push(CentralRecord { entry, header_offset });
    }

    /// Current end of the archive body: the offset the next local header gets.
    pub fn position(&self) -> u64 {
        self.buf.len() as u64
    }

    /// Points entry `index`'s central record at another local header.
    pub fn redirect(&mut self, index: usize, header_offset: u64) {
        self.central[index].header_offset = header_offset;
    }

    pub fn finish(self) -> Vec<u8> {
        self.finish_with(false, None)
    }

    /// Writes Zip64 extra fields and end records even though nothing needs them.
    pub fn finish_zip64(self) -> Vec<u8> {
        self.finish_with(true, None)
    }

    /// Declares `entries` in the end record regardless of how many exist.
    pub fn finish_declaring(self, entries: u16) -> Vec<u8> {
        self.finish_with(false, Some(entries))
    }

    fn finish_with(mut self, zip64: bool, declared_entries: Option<u16>) -> Vec<u8> {
        let cd_offset = self.buf.len() as u64;
        for record in &self.central {
            let e = &record.entry;
            let mut extra = Vec::new();
            if zip64 {
                extra.extend_from_slice(&0x0001u16.to_le_bytes());
                extra.extend_from_slice(&24u16.to_le_bytes());
                extra.extend_from_slice(&e.declared_uncompressed.to_le_bytes());
                extra.extend_from_slice(&(e.payload.len() as u64).to_le_bytes());
                extra.extend_from_slice(&record.header_offset.to_le_bytes());
            }
            let saturate = |v: u64| if zip64 { u32::MAX } else { v.min(u64::from(u32::MAX)) as u32 };
            self.buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            self.buf.extend_from_slice(&[45, 0, 45, 0]);
            self.buf.extend_from_slice(&e.flags.to_le_bytes());
            self.buf.extend_from_slice(&e.method.to_le_bytes());
            self.buf.extend_from_slice(&[0; 4]);
            self.buf.extend_from_slice(&e.crc32.to_le_bytes());
            self.buf.extend_from_slice(&saturate(e.payload.len() as u64).to_le_bytes());
            self.buf.extend_from_slice(&saturate(e.declared_uncompressed).to_le_bytes());
            self.buf.extend_from_slice(&(e.name.len() as u16).to_le_bytes());
            self.buf.extend_from_slice(&(extra.len() as u16).to_le_bytes());
            // Comment length, disk number, internal and external attributes.
            self.buf.extend_from_slice(&[0; 10]);
            self.buf.extend_from_slice(&saturate(record.header_offset).to_le_bytes());
            self.buf.extend_from_slice(&e.name);
            self.buf.extend_from_slice(&extra);
        }
        let cd_size = self.buf.len() as u64 - cd_offset;
        let count = self.central.len() as u64;
        if zip64 {
            let eocd64_offset = self.buf.len() as u64;
            self.buf.extend_from_slice(&0x0606_4b50u32.to_le_bytes());
            self.buf.extend_from_slice(&44u64.to_le_bytes());
            self.buf.extend_from_slice(&[45, 0, 45, 0]);
            self.buf.extend_from_slice(&[0; 8]);
            self.buf.extend_from_slice(&count.to_le_bytes());
            self.buf.extend_from_slice(&count.to_le_bytes());
            self.buf.extend_from_slice(&cd_size.to_le_bytes());
            self.buf.extend_from_slice(&cd_offset.to_le_bytes());
            self.buf.extend_from_slice(&0x0706_4b50u32.to_le_bytes());
            self.buf.extend_from_slice(&0u32.to_le_bytes());
            self.buf.extend_from_slice(&eocd64_offset.to_le_bytes());
            self.buf.extend_from_slice(&1u32.to_le_bytes());
        }
        let short_count = declared_entries.unwrap_or(if zip64 { u16::MAX } else { count as u16 });
        self.buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&[0; 4]);
        self.buf.extend_from_slice(&short_count.to_le_bytes());
        self.buf.extend_from_slice(&short_count.to_le_bytes());
        self.buf.extend_from_slice(&(if zip64 { u32::MAX } else { cd_size as u32 }).to_le_bytes());
        self.buf.extend_from_slice(&(if zip64 { u32::MAX } else { cd_offset as u32 }).to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes());
        self.buf
    }
}

/// A package under construction: edit any part, then [`build`](Self::build).
#[derive(Debug, Clone)]
pub struct Fixture {
    pub manifest: Value,
    pub graph: Value,
    pub pois: Value,
    /// STORE members (`.glb`, `.pmtiles`, …).
    pub blobs: Vec<(String, Vec<u8>)>,
    /// Extra DEFLATE members.
    pub texts: Vec<(String, Vec<u8>)>,
    pub align_store: bool,
    pub write_checksums: bool,
    pub write_content_hash: bool,
}

impl Fixture {
    /// Serialises the archive, filling `checksums` and `content_hash`.
    pub fn build(&self) -> Vec<u8> {
        self.build_with(|_, _| {})
    }

    /// Like [`build`](Self::build), with a hook that may tamper with member
    /// bytes *after* checksums were computed.
    pub fn build_with(&self, mut tamper: impl FnMut(&str, &mut Vec<u8>)) -> Vec<u8> {
        let entries = &self.manifest["entries"];
        let path = |key: &str| entries[key].as_str().unwrap_or_default().to_owned();
        let mut texts: Vec<(String, Vec<u8>)> = vec![
            (path("network_graph"), serde_json::to_vec(&self.graph).expect("graph json")),
            (path("poi_index"), serde_json::to_vec(&self.pois).expect("poi json")),
        ];
        texts.extend(self.texts.iter().cloned());
        texts.retain(|(name, _)| !name.is_empty());

        let mut checksums = BTreeMap::new();
        for (name, bytes) in texts.iter().chain(&self.blobs) {
            checksums.insert(name.clone(), sha256_tag(bytes));
        }
        let mut manifest = self.manifest.clone();
        if self.write_checksums {
            manifest["checksums"] = json!(checksums);
        }
        if self.write_content_hash {
            manifest["content_hash"] = json!(content_hash_of(&checksums));
        }

        let mut zip = ZipWriter::new();
        if self.align_store {
            zip = zip.align_store(64);
        }
        zip.add("manifest.json", &serde_json::to_vec_pretty(&manifest).expect("manifest json"), Compression::Deflate);
        for (name, bytes) in &self.blobs {
            let mut bytes = bytes.clone();
            tamper(name, &mut bytes);
            if !self.align_store {
                // Unaligned exporters land payloads on arbitrary offsets; make sure ours do.
                let would_align = (zip.position() + 30 + name.len() as u64) % 64 == 0;
                zip.pad(usize::from(would_align));
            }
            zip.add(name, &bytes, Compression::Store);
        }
        for (name, bytes) in &texts {
            let mut bytes = bytes.clone();
            tamper(name, &mut bytes);
            zip.add(name, &bytes, Compression::Deflate);
        }
        zip.finish()
    }
}

/// Places authored `(east, north)` metres around a fixture anchor (default: [`ANCHOR`]).
#[derive(Debug, Clone, Copy)]
pub struct Geo {
    lon0: f64,
    lat0: f64,
    metres_per_deg_lon: f64,
    metres_per_deg_lat: f64,
}

impl Default for Geo {
    fn default() -> Self {
        Self::at(ANCHOR.0, ANCHOR.1)
    }
}

impl Geo {
    pub fn at(lon0: f64, lat0: f64) -> Self {
        const A: f64 = 6_378_137.0;
        const E2: f64 = 0.006_694_379_990_141_32;
        let (sin, cos) = lat0.to_radians().sin_cos();
        let w = (1.0 - E2 * sin * sin).sqrt();
        let (meridional, normal) = (A * (1.0 - E2) / (w * w * w), A / w);
        Self { lon0, lat0, metres_per_deg_lon: normal * cos * std::f64::consts::PI / 180.0, metres_per_deg_lat: meridional * std::f64::consts::PI / 180.0 }
    }

    pub fn lon_lat(&self, east_m: f64, north_m: f64) -> (f64, f64) {
        (self.lon0 + east_m / self.metres_per_deg_lon, self.lat0 + north_m / self.metres_per_deg_lat)
    }
}

/// Authoring helper for `network/graph.json`: nodes are placed in metres,
/// `cost_m` defaults to the 3D polyline length.
#[derive(Debug, Clone, Default)]
pub struct GraphAuthor {
    pub geo: Geo,
    pub nodes: Vec<Value>,
    pub edges: Vec<Value>,
    position: HashMap<u64, [f64; 3]>,
    next_edge_id: u64,
}

impl GraphAuthor {
    pub fn new() -> Self {
        Self { next_edge_id: 1_000, ..Self::default() }
    }

    pub fn node(&mut self, id: u64, east_m: f64, north_m: f64, level: (&str, f64), kind: &str) {
        let (lon, lat) = self.geo.lon_lat(east_m, north_m);
        self.position.insert(id, [east_m, north_m, level.1]);
        self.nodes.push(json!({ "id": id, "lon": lon, "lat": lat, "level_id": level.0, "z_m": level.1, "kind": kind }));
    }

    /// Adds an edge; keys in `extra` override or extend the defaults. A
    /// `"via_m": [[east, north, z], …]` key is converted to WGS84 `via`.
    /// Returns the edge id.
    pub fn edge(&mut self, from: u64, to: u64, extra: Value) -> u64 {
        let id = self.next_edge_id;
        self.next_edge_id += 3;
        let mut extra: Map<String, Value> = extra.as_object().cloned().unwrap_or_default();
        let via_m: Vec<[f64; 3]> = extra.remove("via_m").map(|v| serde_json::from_value(v).expect("via_m")).unwrap_or_default();

        let mut length = 0.0;
        let mut previous = self.position[&from];
        for point in via_m.iter().chain(std::iter::once(&self.position[&to])) {
            length += ((point[0] - previous[0]).powi(2) + (point[1] - previous[1]).powi(2) + (point[2] - previous[2]).powi(2)).sqrt();
            previous = *point;
        }
        let mut edge = json!({
            "id": id, "from": from, "to": to, "cost_m": length,
            "step_free": true, "one_way": false, "fare_gate": false, "paid_zone": false, "connector": null,
        });
        if !via_m.is_empty() {
            let via: Vec<Value> = via_m
                .iter()
                .map(|p| {
                    let (lon, lat) = self.geo.lon_lat(p[0], p[1]);
                    json!([lon, lat, p[2]])
                })
                .collect();
            edge["via"] = json!(via);
        }
        for (key, value) in extra {
            edge[key] = value;
        }
        self.edges.push(edge);
        id
    }

    pub fn graph(&self, schema_version: &str) -> Value {
        json!({ "schema_version": schema_version, "nodes": self.nodes, "edges": self.edges })
    }

    /// `at` is `(east_m, north_m)` from the fixture anchor.
    pub fn poi(&self, id: &str, name: Value, category: &str, level: (&str, f64), at: (f64, f64), node: u64) -> Value {
        let (lon, lat) = self.geo.lon_lat(at.0, at.1);
        json!({
            "poi_id": id, "name": name, "category": category, "level_id": level.0,
            "lon": lon, "lat": lat, "z_m": level.1, "nearest_node_id": node, "icon_id": category,
        })
    }
}

pub const LEVEL_B1: (&str, f64) = ("level-b1f", -5.0);
pub const LEVEL_1F: (&str, f64) = ("level-1f", 0.0);
pub const LEVEL_1F_ANNEX: (&str, f64) = ("level-1f-annex", 0.0);
pub const LEVEL_2F: (&str, f64) = ("level-2f", 5.0);

#[derive(Debug, Clone)]
pub struct DemoOptions {
    /// `"1.0"` or `"1.1"`. 1.0 strips every additive v1.1 field.
    pub schema_version: &'static str,
    pub align_store: bool,
    pub frame: Option<&'static str>,
    pub context_glb: bool,
}

impl DemoOptions {
    pub fn v1_1() -> Self {
        Self { schema_version: "1.1", align_store: true, frame: Some("station-local-tp"), context_glb: true }
    }

    pub fn v1_0() -> Self {
        Self { schema_version: "1.0", align_store: false, frame: None, context_glb: false }
    }
}

const V1_1_EDGE_KEYS: [&str; 7] = ["asset_id", "key", "reversible", "fare_zone_id", "indoor", "width_m", "door_hint"];

/// A three-storey synthetic station exercising every routing feature.
///
/// ```text
///  1F   100 ─ 101 ─ 102 ─ 103 ─ 104 ─ 150 ─ 151 (annex building)
///        │     │     │     │     │
///       108   120   105   130   111 (EV-B)        108: south entrance, outdoor diagonal from 100
///  (outdoor) stairs  │   escalator                109: reached from 104, or through fare zone B (105-170-109)
///                   110 (EV-A) / 122 (east stairs)
///  2F   200 ─ 201 ─ 202 ─ 203 ─ 204       202 ─ 240 (gate) ─ 241 (platform, fare zone A)
///  B1F        301 ─ 302 ─ 305 ─ 310 (EV-A)
/// ```
///
/// Step-free links between 1F and 2F are exactly the two elevators, `ev-a`
/// (preferred) and `ev-b` (the detour). Blocking both leaves stairs and an
/// escalator as the only ways up.
pub fn demo_station(options: &DemoOptions) -> Fixture {
    let v1_1 = options.schema_version != "1.0";
    let mut g = GraphAuthor::new();
    let wide = json!({ "width_m": 3.0, "indoor": true });

    for (id, x, y, level, kind) in [
        (100, 0.0, 0.0, LEVEL_1F, "entrance"),
        (101, 20.0, 0.0, LEVEL_1F, "walk"),
        (102, 40.0, 0.0, LEVEL_1F, "walk"),
        (103, 60.0, 0.0, LEVEL_1F, "walk"),
        (104, 80.0, 0.0, LEVEL_1F, "walk"),
        (105, 40.0, 20.0, LEVEL_1F, "walk"),
        (108, 40.0, -40.0, LEVEL_1F, "entrance"),
        (109, 80.0, 20.0, LEVEL_1F, "walk"),
        (110, 40.0, 25.0, LEVEL_1F, "elevator"),
        (111, 85.0, 0.0, LEVEL_1F, "elevator"),
        (120, 20.0, 5.0, LEVEL_1F, "landing"),
        (121, 20.0, -5.0, LEVEL_1F, "landing"),
        (122, 45.0, 20.0, LEVEL_1F, "landing"),
        (130, 60.0, 5.0, LEVEL_1F, "landing"),
        (170, 60.0, 20.0, LEVEL_1F, "walk"),
        (150, 100.0, 0.0, LEVEL_1F_ANNEX, "walk"),
        (151, 120.0, 0.0, LEVEL_1F_ANNEX, "walk"),
        (200, 0.0, 0.0, LEVEL_2F, "walk"),
        (201, 20.0, 0.0, LEVEL_2F, "walk"),
        (202, 40.0, 0.0, LEVEL_2F, "walk"),
        (203, 60.0, 0.0, LEVEL_2F, "walk"),
        (204, 80.0, 0.0, LEVEL_2F, "walk"),
        (205, 40.0, 20.0, LEVEL_2F, "walk"),
        (210, 40.0, 25.0, LEVEL_2F, "elevator"),
        (211, 85.0, 0.0, LEVEL_2F, "elevator"),
        (220, 20.0, 15.0, LEVEL_2F, "landing"),
        (222, 45.0, 30.0, LEVEL_2F, "landing"),
        (230, 60.0, 15.0, LEVEL_2F, "landing"),
        (240, 40.0, -8.0, LEVEL_2F, "gate"),
        (241, 40.0, -20.0, LEVEL_2F, "platform"),
        (301, 20.0, 0.0, LEVEL_B1, "walk"),
        (302, 40.0, 0.0, LEVEL_B1, "walk"),
        (305, 40.0, 20.0, LEVEL_B1, "walk"),
        (310, 40.0, 25.0, LEVEL_B1, "elevator"),
        (321, 20.0, -15.0, LEVEL_B1, "landing"),
    ] {
        g.node(id, x, y, level, kind);
    }

    // Concourses.
    for (a, b) in [(100, 101), (101, 102), (102, 103), (103, 104), (200, 201), (201, 202), (202, 203), (203, 204), (301, 302)] {
        g.edge(a, b, wide.clone());
    }
    for (a, b) in [(102, 105), (105, 110), (104, 111), (101, 120), (101, 121), (103, 130), (105, 122), (104, 109), (102, 108)] {
        g.edge(a, b, wide.clone());
    }
    for (a, b) in [(202, 205), (205, 210), (204, 211), (201, 220), (203, 230), (205, 222), (302, 305), (305, 310), (301, 321)] {
        g.edge(a, b, wide.clone());
    }
    // Annex building: its own IMDF level, same storey and floor mesh as 1F.
    g.edge(104, 150, wide.clone());
    g.edge(150, 151, wide.clone());
    // Shorter than the concourse, but in the rain.
    g.edge(100, 108, json!({ "indoor": false, "width_m": 4.0, "key": "edge-plaza" }));
    // Shorter than the concourse, but too narrow for a wheelchair.
    g.edge(205, 204, json!({ "width_m": 0.6, "indoor": true, "key": "edge-narrow" }));
    // A paid concourse lying between two unpaid points.
    g.edge(105, 170, json!({ "fare_zone_id": "zone-b", "paid_zone": true, "width_m": 3.0 }));
    g.edge(170, 109, json!({ "fare_zone_id": "zone-b", "paid_zone": true, "width_m": 3.0 }));
    // Platform behind a fare gate.
    g.edge(202, 240, json!({ "fare_gate": true, "asset_id": "gate-central", "width_m": 0.9, "name": { "ja": "中央改札", "en": "the Central Gate" } }));
    g.edge(240, 241, json!({ "fare_zone_id": "zone-a", "paid_zone": true, "width_m": 3.0 }));

    // Elevator A: every pair of its three stops.
    let cab =
        |unit: &str| json!({ "connector": "elevator", "asset_id": "ev-a", "unit_id": unit, "width_m": 0.9, "door_hint": { "entry": "front", "exit": "rear" } });
    g.edge(310, 110, cab("unit-ev-a-b1f"));
    g.edge(110, 210, cab("unit-ev-a-1f"));
    g.edge(310, 210, cab("unit-ev-a-b1f"));
    g.edge(111, 211, json!({ "connector": "elevator", "asset_id": "ev-b", "unit_id": "unit-ev-b", "width_m": 0.9 }));
    // Stairs, with mid-landings.
    g.edge(
        120,
        220,
        json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-north", "unit_id": "unit-stairs-north", "via_m": [[20.0, 10.0, 2.5]] }),
    );
    g.edge(
        121,
        321,
        json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-south", "unit_id": "unit-stairs-south", "via_m": [[20.0, -10.0, -2.5]] }),
    );
    g.edge(
        122,
        222,
        json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-east", "unit_id": "unit-stairs-east", "via_m": [[45.0, 25.0, 2.5]] }),
    );
    // One-way up escalator that the operator can flip at rush hour.
    g.edge(
        130,
        230,
        json!({ "connector": "escalator", "step_free": false, "one_way": true, "reversible": true, "asset_id": "esc-1", "unit_id": "unit-esc-1" }),
    );

    let l10n = |ja: &str, en: &str| json!({ "ja": ja, "en": en });
    let ja = |ja: &str| json!({ "ja": ja });
    let mut pois = vec![
        g.poi("poi-ticket-office", l10n("きっぷうりば", "Ticket Office"), "ticketing", LEVEL_1F, (20.0, 2.0), 101),
        g.poi("poi-info", l10n("案内所", "Information Desk"), "information", LEVEL_2F, (20.0, -2.0), 201),
        g.poi("poi-restroom-m", ja("男子トイレ"), "restroom.male", LEVEL_1F, (60.0, -3.0), 103),
        g.poi("poi-restroom-f", ja("女子トイレ"), "restroom.female", LEVEL_1F, (62.0, -3.0), 103),
        g.poi("poi-restroom-acc", l10n("多機能トイレ", "Accessible Restroom"), "restroom.wheelchair", LEVEL_2F, (80.0, -3.0), 204),
        g.poi("poi-locker", l10n("コインロッカー", "Coin Lockers"), "coinlocker", LEVEL_1F, (80.0, 3.0), 104),
        g.poi("poi-atm", l10n("ATMコーナー", "ATM"), "atm", LEVEL_1F, (40.0, 3.0), 102),
        g.poi("poi-nursing", l10n("授乳室", "Nursing Room"), "mothersroom", LEVEL_2F, (60.0, -3.0), 203),
        g.poi("poi-bus", l10n("バスのりば", "Bus Terminal"), "bus", LEVEL_1F, (40.0, -42.0), 108),
        g.poi("poi-firstaid", ja("救護室"), "firstaid", LEVEL_B1, (40.0, -3.0), 302),
        g.poi("poi-elevator-a", l10n("エレベーター", "Elevator"), "elevator", LEVEL_1F, (40.0, 26.0), 110),
        g.poi("poi-escalator", ja("エスカレーター"), "escalator", LEVEL_1F, (60.0, 6.0), 130),
        g.poi("poi-cafe", l10n("カフェ ミドリ", "Cafe Midori"), "room", LEVEL_2F, (0.0, 3.0), 200),
        g.poi("poi-books", ja("東口書店"), "room", LEVEL_1F, (0.0, 3.0), 100),
        g.poi("poi-bakery", l10n("ﾊﾟﾝ工房 こむぎ", "Komugi Bakery"), "room", LEVEL_B1, (20.0, 3.0), 301),
        g.poi("poi-platform-1", l10n("１番線ホーム", "Platform 1"), "platform", LEVEL_2F, (40.0, -22.0), 241),
        g.poi("poi-void", ja("吹き抜け"), "opentobelow", LEVEL_2F, (10.0, 10.0), 200),
        g.poi("poi-gate", l10n("中央改札", "Central Gate"), "faregate", LEVEL_2F, (40.0, -8.0), 240),
        g.poi("poi-annex-kiosk", l10n("アネックス売店", "Annex Kiosk"), "room", LEVEL_1F_ANNEX, (120.0, 2.0), 151),
        // Snapped to a node that does not exist: the loader must skip it.
        g.poi("poi-orphan", ja("迷子"), "room", LEVEL_1F, (0.0, 0.0), 99_999),
    ];
    pois[0]["edge_id"] = json!(1_000);
    pois[0]["offset_t"] = json!(1.0);
    pois[12]["search"] = json!(["こーひー", "coffee"]);

    let mut graph = g.graph(options.schema_version);
    if !v1_1 {
        for edge in graph["edges"].as_array_mut().expect("edges") {
            let edge = edge.as_object_mut().expect("edge");
            for key in V1_1_EDGE_KEYS {
                edge.remove(key);
            }
        }
    }

    let floor = |level: (&str, f64), ordinal: i32, short: &str, glb: &str| json!({ "level_id": level.0, "ordinal": ordinal, "short_name": short, "name": { "ja": short, "en": short }, "z_m": level.1, "glb_path": glb });
    let mut floors = vec![
        floor(LEVEL_2F, 1, "2F", "3d/floors/2f.glb"),
        floor(LEVEL_1F_ANNEX, 0, "1F", "3d/floors/1f.glb"),
        floor(LEVEL_B1, -1, "B1F", "3d/floors/b1f.glb"),
        floor(LEVEL_1F, 0, "1F", "3d/floors/1f.glb"),
    ];
    let mut entries = json!({
        "imdf_manifest": "imdf/manifest.json",
        "tileset_3d": "3d/tileset.json",
        "circulation_glb": "3d/circulation.glb",
        "network_graph": "network/graph.json",
        "poi_index": "network/poi_index.json",
    });
    let mut blobs = vec![
        ("3d/circulation.glb".to_owned(), fake_glb(4_096, 1)),
        ("3d/floors/1f.glb".to_owned(), fake_glb(2_048, 2)),
        ("3d/floors/2f.glb".to_owned(), fake_glb(1_500, 3)),
        ("3d/floors/b1f.glb".to_owned(), fake_glb(900, 4)),
    ];
    if options.context_glb {
        entries["context_glb"] = json!("3d/context.glb");
        blobs.push(("3d/context.glb".to_owned(), fake_glb(700, 5)));
    }

    let mut manifest = json!({
        "schema_version": options.schema_version,
        "station_id": "demo-central",
        "name": { "ja": "デモ中央", "en": "Demo Central" },
        "generated_at": rfc3339(NOW_MS - 86_400_000),
        "generator": { "tool": "kanizu", "version": "0.0.0-testkit" },
        "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
        "entries": entries,
        "credits": ["Synthetic fixture generated by knz-core testkit"],
    });
    if let Some(frame) = options.frame {
        manifest["frame"] = json!(frame);
    }
    if v1_1 {
        let (lon, lat) = g.geo.lon_lat(0.0, 0.0);
        manifest["vertical_datum"] = json!("TP");
        manifest["portals"] = json!([
            { "id": "portal-west", "level_id": LEVEL_1F.0, "lon": lon, "lat": lat, "z_m": 0.0, "target_station_id": "demo-west", "name": { "ja": "西連絡通路", "en": "West Passage" } }
        ]);
        floors[0]["external_codes"] = json!({ "operator-x": ["02", "2"] });
        floors[3]["external_codes"] = json!({ "operator-x": ["01"] });
        // The main building sorts before the annex on their shared storey.
        floors[3]["display_order"] = json!(0);
        floors[1]["display_order"] = json!(1);
    }
    manifest["floors"] = json!(floors);

    Fixture {
        manifest,
        graph,
        pois: json!({ "schema_version": options.schema_version, "pois": pois }),
        blobs,
        texts: vec![
            ("imdf/manifest.json".to_owned(), br#"{"version":"1.0.0","language":"ja"}"#.to_vec()),
            ("3d/tileset.json".to_owned(), br#"{"asset":{"version":"1.1"}}"#.to_vec()),
        ],
        align_store: options.align_store,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Deterministic xorshift generator; fixtures must not depend on a seed source.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// Uniform in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }

    pub fn chance(&mut self, p: f64) -> bool {
        self.unit() < p
    }
}

/// A random multi-storey grid station: jittered concourse grids joined by
/// elevators, stairs and one-way escalators, with random costs, widths,
/// one-way corridors and non-step-free patches. Two elevator shafts stop at
/// every storey, so rides of several segments exist.
pub fn random_station(seed: u64, storeys: usize, cols: usize, rows: usize) -> Fixture {
    let mut rng = Rng::new(seed);
    let mut g = GraphAuthor::new();
    let levels: Vec<(String, f64)> = (0..storeys).map(|s| (format!("level-{s}"), s as f64 * 4.5)).collect();
    let id = |storey: usize, col: usize, row: usize| (storey * 10_000 + row * 100 + col) as u64 * 2 + 1;

    for (s, level) in levels.iter().enumerate() {
        for row in 0..rows {
            for col in 0..cols {
                let (jx, jy) = (rng.unit() * 4.0 - 2.0, rng.unit() * 4.0 - 2.0);
                g.node(id(s, col, row), col as f64 * 10.0 + jx, row as f64 * 10.0 + jy, (&level.0, level.1), "walk");
            }
        }
        for row in 0..rows {
            for col in 0..cols {
                for (dc, dr) in [(1, 0), (0, 1)] {
                    let (c2, r2) = (col + dc, row + dr);
                    if c2 >= cols || r2 >= rows || !rng.chance(0.88) {
                        continue;
                    }
                    let mut extra = json!({ "step_free": !rng.chance(0.15), "one_way": rng.chance(0.05) });
                    if rng.chance(0.5) {
                        extra["width_m"] = json!(0.5 + rng.unit() * 2.5);
                    }
                    if rng.chance(0.1) {
                        extra["indoor"] = json!(false);
                    }
                    let edge = g.edge(id(s, col, row), id(s, c2, r2), extra);
                    // Detours: some corridors are longer than they look.
                    let last = g.edges.last_mut().expect("edge");
                    let stretched = last["cost_m"].as_f64().expect("cost") * (1.0 + rng.unit() * 0.6);
                    last["cost_m"] = json!(stretched);
                    last["key"] = json!(format!("k{edge}"));
                }
            }
        }
    }
    let mut asset = 0;
    for s in 0..storeys.saturating_sub(1) {
        for _ in 0..(cols * rows / 6).max(2) {
            let (col, row) = (rng.below(cols as u64) as usize, rng.below(rows as u64) as usize);
            asset += 1;
            let extra = match rng.below(3) {
                0 => json!({ "connector": "elevator", "asset_id": format!("ev-{asset}"), "width_m": 0.9 }),
                1 => json!({ "connector": "stairs", "step_free": false, "asset_id": format!("st-{asset}") }),
                _ => json!({ "connector": "escalator", "step_free": false, "one_way": true, "reversible": rng.chance(0.5), "asset_id": format!("es-{asset}") }),
            };
            g.edge(id(s, col, row), id(s + 1, col, row), extra);
        }
    }

    let pois: Vec<Value> = (0..cols * rows * storeys / 3)
        .map(|i| {
            let (s, col, row) = (rng.below(storeys as u64) as usize, rng.below(cols as u64) as usize, rng.below(rows as u64) as usize);
            let category = ["room", "restroom", "coinlocker", "atm", "ticketing", "information"][i % 6];
            let level = (levels[s].0.as_str(), levels[s].1);
            g.poi(
                &format!("poi-{i}"),
                json!({ "ja": format!("施設{i}"), "en": format!("Facility {i}") }),
                category,
                level,
                (col as f64 * 10.0, row as f64 * 10.0),
                id(s, col, row),
            )
        })
        .collect();

    for shaft in 0..2 {
        let (col, row) = (rng.below(cols as u64) as usize, rng.below(rows as u64) as usize);
        for s in 0..storeys.saturating_sub(1) {
            g.edge(id(s, col, row), id(s + 1, col, row), json!({ "connector": "elevator", "asset_id": format!("shaft-{shaft}"), "width_m": 0.9 }));
        }
    }

    let floors: Vec<Value> = levels
        .iter()
        .enumerate()
        .map(|(s, level)| json!({ "level_id": level.0, "ordinal": s, "short_name": format!("{}F", s + 1), "z_m": level.1, "glb_path": format!("3d/floors/{s}.glb") }))
        .collect();
    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": format!("random-{seed}"),
            "name": { "ja": "ランダム駅", "en": "Random Station" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "floors": floors,
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": [],
        }),
        graph: g.graph("1.1"),
        pois: json!(pois),
        blobs: (0..storeys).map(|s| (format!("3d/floors/{s}.glb"), fake_glb(256, s as u8))).collect(),
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}

/// Fare-zone layout of [`gated_station`], by column of its grid.
pub const GATED_COLS: usize = 16;
pub const GATED_ROWS: usize = 8;

/// The fare zone of a [`gated_station`] grid column below the corridor: `""` (unpaid),
/// `"zone-a"`, or `"paid"` (the legacy catch-all, as two islands).
pub fn gated_zone(col: usize) -> &'static str {
    match col {
        0..=5 | 10..=11 => "",
        6..=9 => "zone-a",
        // Two islands (rows 0-3 and 4-7) with no edge between them.
        _ => "paid",
    }
}

/// Graph node id of a [`gated_station`] grid cell.
pub fn gated_node(col: usize, row: usize) -> u64 {
    (row * 100 + col) as u64 + 1
}

/// A one-storey station built to trap fare-gate bugs.
///
/// ```text
///  row 8   ═══════════ unpaid corridor (long way round) ═══════════
///  rows    U1 (cols 0-5) │ zone-a (6-9) │ U2 (10-11) │ paid island P1 (12-15, rows 0-3)
///  0..7                  │              │            │ paid island P2 (12-15, rows 4-7)
///  row -1        zone-b shortcut 5 → 10 (no gates: an unpaid → paid → unpaid cut-through)
/// ```
///
/// Gates (randomly placed, at least one per boundary) join U1↔zone-a,
/// zone-a↔U2 and U2↔each legacy island. P1 and P2 share the legacy
/// `"paid"` zone but have no edge between them. Restrooms, lockers,
/// platforms and exits are scattered at random, snapped to nodes.
pub fn gated_station(seed: u64) -> Fixture {
    let mut rng = Rng::new(seed);
    let mut g = GraphAuthor::new();
    let level = LEVEL_1F;
    let id = gated_node;
    for row in 0..=GATED_ROWS {
        for col in 0..GATED_COLS {
            let (jx, jy) = (rng.unit() * 2.0 - 1.0, rng.unit() * 2.0 - 1.0);
            g.node(id(col, row), col as f64 * 8.0 + jx, row as f64 * 8.0 + jy, level, "walk");
        }
    }
    for col in 5..=10 {
        g.node(9_000 + col as u64, col as f64 * 8.0, -6.0, level, "walk");
    }
    let zone_of = |col: usize, row: usize| if row == GATED_ROWS { "" } else { gated_zone(col) };
    let attrs = |zone: &str| match zone {
        "" => json!({ "width_m": 3.0 }),
        "paid" => json!({ "paid_zone": true, "width_m": 3.0 }),
        other => json!({ "fare_zone_id": other, "paid_zone": true, "width_m": 3.0 }),
    };
    let island = |col: usize, row: usize| (col >= 12 && row < GATED_ROWS).then_some(row < GATED_ROWS / 2);
    let mut gates = Vec::new();
    for row in 0..=GATED_ROWS {
        for col in 0..GATED_COLS {
            for (c2, r2) in [(col + 1, row), (col, row + 1)] {
                if c2 >= GATED_COLS || r2 > GATED_ROWS {
                    continue;
                }
                let (z1, z2) = (zone_of(col, row), zone_of(c2, r2));
                if z1 == z2 && island(col, row) == island(c2, r2) {
                    // The corridor joins only unpaid columns.
                    if row == GATED_ROWS || r2 < GATED_ROWS || z1.is_empty() {
                        g.edge(id(col, row), id(c2, r2), attrs(z1));
                    }
                } else if z1 != z2 && r2 == row {
                    gates.push((id(col, row), id(c2, r2), row));
                }
            }
        }
    }
    // Rows 1 and 6 always have a gate (one per legacy island); the rest of
    // each boundary is a wall with the odd extra gate.
    for (i, (a, b, row)) in gates.iter().enumerate() {
        if *row == 1 || *row == 6 || rng.chance(0.3) {
            g.edge(*a, *b, json!({ "fare_gate": true, "width_m": 0.9, "asset_id": format!("gate-{a}-{b}"), "name": { "ja": format!("改札{i}"), "en": format!("Gate {i}") } }));
        }
    }
    // The cut-through: much shorter than the corridor, through a paid zone.
    g.edge(id(5, 0), 9_005, json!({ "width_m": 3.0 }));
    for col in 5..10 {
        g.edge(9_000 + col as u64, 9_001 + col as u64, json!({ "fare_zone_id": "zone-b", "paid_zone": true, "width_m": 3.0 }));
    }
    g.edge(9_010, id(10, 0), json!({ "width_m": 3.0 }));

    let mut pois = Vec::new();
    for i in 0..48 {
        let (col, row) = (rng.below(GATED_COLS as u64) as usize, rng.below(GATED_ROWS as u64) as usize);
        let category = ["restroom", "coinlocker", "restroom", "platform", "exit", "atm"][i % 6];
        let at = (col as f64 * 8.0, row as f64 * 8.0);
        pois.push(g.poi(&format!("poi-{i}"), json!({ "ja": format!("施設{i}"), "en": format!("Facility {i}") }), category, level, at, id(col, row)));
    }
    pois.push(g.poi("poi-desk", json!({ "ja": "案内所", "en": "Information" }), "information", level, (0.0, 0.0), id(0, 0)));

    Fixture {
        manifest: json!({
            "schema_version": "1.1",
            "station_id": format!("gated-{seed}"),
            "name": { "ja": "改札駅", "en": "Gated Station" },
            "generated_at": rfc3339(NOW_MS),
            "anchor": { "lon": ANCHOR.0, "lat": ANCHOR.1, "elev_m": ANCHOR.2 },
            "floors": [{ "level_id": level.0, "ordinal": 0, "short_name": "1F", "z_m": level.1, "glb_path": "3d/floors/1f.glb" }],
            "entries": { "network_graph": "network/graph.json", "poi_index": "network/poi_index.json" },
            "credits": [],
        }),
        graph: g.graph("1.1"),
        pois: json!(pois),
        blobs: vec![("3d/floors/1f.glb".to_owned(), fake_glb(256, 1))],
        texts: Vec::new(),
        align_store: true,
        write_checksums: true,
        write_content_hash: true,
    }
}
