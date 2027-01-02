//! `world/index.json` (`world-index.v1`): what the world map and its search
//! need before any station is opened.
//!
//! `catalog.json` stays the authority for which stations exist. The index is
//! built from the same packages at the same moment and carries the catalog's
//! `generated_at`, so the two cannot disagree. It is signed in
//! [`SigningDomain::World`].
//!
//! The size limits are part of the contract: a phone downloads the whole
//! index, and a copy ships with the app.

use std::collections::HashSet;

use knz_core::time::parse_rfc3339;
use knz_core::world::WorldIndex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::footprint::{self, Vertex};
use crate::clock::UnixMillis;
use crate::model::L10n;
use crate::package::StationPackage;
use crate::signing::{canonical_json, verify_in, CatalogSigner, SigningDomain, SigningError, TrustedKeys, VerifyError};

pub const SCHEMA: &str = "world-index.v1";
pub const MAX_FOOTPRINT_VERTICES: usize = 64;
pub const MAX_FACILITIES: usize = 80;
/// Compressed size of one indoor station's entry.
pub const MAX_INDOOR_BYTES: usize = 4_000;
/// Plain size of one non-indoor station's entry.
pub const MAX_DOT_BYTES: usize = 300;
/// Compressed size of the signed file.
pub const MAX_INDEX_BYTES: usize = 400_000;
/// A ground floor this far from the terrain is reported.
pub const TERRAIN_TOLERANCE_M: f64 = 2.0;

/// An outline is not coarsened below this to save bytes.
const MIN_FOOTPRINT_VERTICES: usize = 16;
/// Half the least width of a bounds rectangle, degrees × 1e7 (about 5 m).
const MIN_HALF_EXTENT_E7: i64 = 500;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum WorldIndexError {
    #[error("the world map entry of `{station_id}` is {bytes} bytes; the limit is {limit}")]
    StationTooLarge { station_id: String, bytes: usize, limit: usize },
    #[error("the world index is {0} bytes compressed; the limit is {MAX_INDEX_BYTES}")]
    IndexTooLarge(usize),
    /// `knz-core`, which every client reads the index with, refuses it.
    #[error("the world index is not valid: {0}")]
    Invalid(String),
    #[error(transparent)]
    Signing(#[from] SigningError),
}

/// A name as `world-index.v1` has it: `en` is left out, never empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldName {
    pub ja: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub en: Option<String>,
}

impl WorldName {
    /// `None` when neither text says anything.
    pub fn new(ja: &str, en: &str) -> Option<Self> {
        let (ja, en) = (ja.trim(), en.trim());
        let ja = if ja.is_empty() { en } else { ja };
        (!ja.is_empty()).then(|| Self { ja: ja.to_owned(), en: (!en.is_empty() && en != ja).then(|| en.to_owned()) })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathKind {
    #[serde(rename = "n02")]
    N02,
    #[serde(rename = "station_to_station")]
    StationToStation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldLine {
    pub line_id: String,
    pub railway: String,
    pub name: WorldName,
    pub code: String,
    pub color_rgb: [u8; 3],
    /// `[lon, lat]`, degrees × 1e7.
    pub path_e7: Vec<Vec<[i32; 2]>>,
    pub path_kind: PathKind,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldShell {
    pub ring: usize,
    pub bottom_mm: i32,
    pub top_mm: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldExit {
    pub node_id: u32,
    pub name: WorldName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldFacility {
    pub poi_id: String,
    /// As the package authored it; clients classify it themselves.
    pub category: String,
    pub level_id: String,
    pub name: WorldName,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldStation {
    pub station_id: String,
    pub name: WorldName,
    pub aliases: Vec<String>,
    pub center_e7: [i32; 2],
    pub line_ids: Vec<String>,
    pub station_codes: Vec<String>,
    pub footprint_e7: Vec<Vec<[i32; 2]>>,
    pub shell: Vec<WorldShell>,
    pub exits: Vec<WorldExit>,
    pub facilities: Vec<WorldFacility>,
    pub indoor: bool,
    /// Whether the package has a published calibration that can name a car. Advice without one would be a guess.
    pub car_advice: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WorldIndexDoc {
    pub schema: &'static str,
    pub catalog_generated_at: String,
    pub lines: Vec<WorldLine>,
    pub stations: Vec<WorldStation>,
}

/// What the packages cannot say: the railway lines, each station's place on
/// them, and the stations that have no indoor map. Empty by default.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorldConfig {
    pub lines: Vec<WorldLine>,
    pub stations: Vec<ConfiguredStation>,
}

/// Railway facts about one station, published or not.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ConfiguredStation {
    pub station_id: String,
    pub aliases: Vec<String>,
    pub line_ids: Vec<String>,
    pub station_codes: Vec<String>,
    /// Height of the terrain here, above the package's vertical datum.
    pub terrain_elev_m: Option<f64>,
    /// How to show the station while it has no publication. Without it, an
    /// unpublished station is not on the map.
    pub dot: Option<Dot>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dot {
    pub name: WorldName,
    pub center_e7: [i32; 2],
}

impl WorldConfig {
    /// Reads and checks a configuration file, so that a mistake in it stops
    /// the gateway at startup and not at the next publish.
    pub fn parse(bytes: &[u8]) -> Result<Self, WorldIndexError> {
        let config: Self = serde_json::from_slice(bytes).map_err(|e| WorldIndexError::Invalid(e.to_string()))?;
        // Give every entry a dot, so that the reader's rules see all of them.
        let placeholder = Dot { name: WorldName { ja: "-".to_owned(), en: None }, center_e7: [0, 0] };
        let stations = config.stations.iter().map(|station| station.entry(station.dot.as_ref().unwrap_or(&placeholder))).collect();
        read_back(&WorldIndexDoc { schema: SCHEMA, catalog_generated_at: crate::clock::rfc3339(0), lines: config.lines.clone(), stations })?;
        config.dots().try_for_each(|dot| check_dot(&dot))?;
        Ok(config)
    }

    fn station(&self, station_id: &str) -> Option<&ConfiguredStation> {
        self.stations.iter().find(|station| station.station_id == station_id)
    }

    fn dots(&self) -> impl Iterator<Item = WorldStation> + '_ {
        self.stations.iter().filter_map(|station| Some(station.entry(station.dot.as_ref()?)))
    }
}

impl ConfiguredStation {
    fn entry(&self, dot: &Dot) -> WorldStation {
        WorldStation {
            station_id: self.station_id.clone(),
            name: dot.name.clone(),
            aliases: self.aliases.clone(),
            center_e7: dot.center_e7,
            line_ids: self.line_ids.clone(),
            station_codes: self.station_codes.clone(),
            footprint_e7: Vec::new(),
            shell: Vec::new(),
            exits: Vec::new(),
            facilities: Vec::new(),
            indoor: false,
            car_advice: false,
        }
    }
}

/// The bytes `value` takes up in the signed file. Key order matters to the
/// compressor, so a size measured on any other form can be off.
fn json<T: Serialize>(value: &T) -> Vec<u8> {
    canonical_json(&serde_json::to_value(value).expect("world index types serialise")).expect("world index types hold integers only")
}

/// Size of `bytes` as a CDN would send them.
pub fn compressed_len(bytes: &[u8]) -> usize {
    miniz_oxide::deflate::compress_to_vec_zlib(bytes, 6).len()
}

fn check_dot(dot: &WorldStation) -> Result<(), WorldIndexError> {
    let bytes = json(dot).len();
    if bytes > MAX_DOT_BYTES {
        return Err(WorldIndexError::StationTooLarge { station_id: dot.station_id.clone(), bytes, limit: MAX_DOT_BYTES });
    }
    Ok(())
}

fn e7(degrees: f64) -> i32 {
    // ±180° is ±1.8e9, which an `i32` holds.
    (degrees * 1e7).round() as i32
}

/// The catalog's bounds as a ring, widened where the walking graph is a line or a point.
fn bounds_ring([west, south, east, north]: [f64; 4]) -> Vec<[i32; 2]> {
    let widen = |low: f64, high: f64, limit: i64| {
        let (low, high) = (i64::from(e7(low)), i64::from(e7(high)));
        let middle = (low + high) / 2;
        [low.min(middle - MIN_HALF_EXTENT_E7), high.max(middle + MIN_HALF_EXTENT_E7)].map(|v| v.clamp(-limit, limit) as i32)
    };
    let ([west, east], [south, north]) = (widen(west, east, 1_800_000_000), widen(south, north, 900_000_000));
    vec![[west, south], [east, south], [east, north], [west, north]]
}

fn footprint(package: &StationPackage, bounds: [f64; 4], max_vertices: usize) -> Vec<Vec<[i32; 2]>> {
    let project = |[lon, lat]: [f64; 2]| Vertex { e7: [e7(lon), e7(lat)], m: package.frame.to_enu(lon, lat) };
    let outline = package.world.outline.iter().map(|ring| ring.iter().copied().map(project).collect()).collect();
    let rings = footprint::simplify(outline, max_vertices);
    if rings.is_empty() {
        vec![bounds_ring(bounds)]
    } else {
        rings
    }
}

/// The entry of a station whose package is published, and what an operator
/// should know about it. Refused when it cannot be cut to
/// [`MAX_INDOOR_BYTES`].
pub fn indoor_station(
    station_id: &str,
    name: &L10n,
    package: &StationPackage,
    car_advice: bool,
    config: &WorldConfig,
) -> Result<(WorldStation, Vec<String>), WorldIndexError> {
    let world = &package.world;
    let anchor = package.frame.anchor();
    let bounds = package.package_ref(0).bounds;
    let configured = config.station(station_id).cloned().unwrap_or_default();
    let mut warnings = world.warnings.clone();
    if let Some(terrain_m) = configured.terrain_elev_m {
        let gap_m = world.ground_elev_m - terrain_m;
        if gap_m.abs() > TERRAIN_TOLERANCE_M {
            warnings.push(format!("the ground floor is at {:.1} m but the terrain is at {terrain_m:.1} m ({gap_m:+.1} m)", world.ground_elev_m));
        }
    }

    let mut facilities: Vec<_> = world.facilities.iter().take(MAX_FACILITIES).collect();
    let mut max_vertices = MAX_FOOTPRINT_VERTICES;
    let with_footprint = |max_vertices| {
        let footprint_e7 = footprint(package, bounds, max_vertices);
        let shell =
            (0..footprint_e7.len()).flat_map(|ring| world.volumes_mm.iter().map(move |&[bottom_mm, top_mm]| WorldShell { ring, bottom_mm, top_mm })).collect();
        (footprint_e7, shell)
    };
    let (footprint_e7, shell) = with_footprint(max_vertices);
    let mut entry = WorldStation {
        station_id: station_id.to_owned(),
        name: WorldName::new(&name.ja, &name.en).unwrap_or_else(|| WorldName { ja: station_id.to_owned(), en: None }),
        aliases: configured.aliases,
        center_e7: [e7(anchor.lon), e7(anchor.lat)],
        line_ids: configured.line_ids,
        station_codes: configured.station_codes,
        footprint_e7,
        shell,
        exits: world.exits.clone(),
        facilities: facilities.iter().map(|ranked| ranked.facility.clone()).collect(),
        indoor: true,
        car_advice,
    };

    // Over the limit: shops and the like go first, then outline detail, and
    // only then a lift or a toilet. Exits are never cut.
    loop {
        let bytes = compressed_len(&json(&entry));
        if bytes <= MAX_INDOOR_BYTES {
            break;
        }
        if facilities.last().is_some_and(|last| !last.essential) {
            facilities.pop();
            entry.facilities.pop();
        } else if max_vertices > MIN_FOOTPRINT_VERTICES {
            max_vertices /= 2;
            (entry.footprint_e7, entry.shell) = with_footprint(max_vertices);
        } else if facilities.pop().is_some() {
            entry.facilities.pop();
        } else {
            return Err(WorldIndexError::StationTooLarge { station_id: station_id.to_owned(), bytes, limit: MAX_INDOOR_BYTES });
        }
    }
    let wanted = world.facilities.len().min(MAX_FACILITIES);
    if entry.facilities.len() < wanted || max_vertices < MAX_FOOTPRINT_VERTICES {
        warnings.push(format!(
            "the world map entry was cut to fit {MAX_INDOOR_BYTES} bytes: {} of {wanted} facilities, outline of at most {max_vertices} points",
            entry.facilities.len()
        ));
    }
    Ok((entry, warnings))
}

/// Whether `indexed`, a station of a signed index, says what `entry` does about
/// everything that comes from the package. What the configuration adds goes
/// out with the next release; on its own it is no reason for one, or two
/// gateways that are configured differently would never stop.
pub fn is_same_indoors(indexed: &Value, entry: &WorldStation) -> bool {
    let entry = serde_json::to_value(entry).expect("world index types serialise");
    let configured = |member: &str| matches!(member, "aliases" | "line_ids" | "station_codes");
    entry.as_object().is_some_and(|entry| entry.iter().all(|(member, value)| configured(member) || indexed[member] == *value))
}

/// The index of `indoor` stations and every configured dot that is not among them.
pub fn build(catalog_generated_at: String, indoor: Vec<WorldStation>, config: &WorldConfig) -> WorldIndexDoc {
    let published: HashSet<String> = indoor.iter().map(|station| station.station_id.clone()).collect();
    let mut stations = indoor;
    stations.extend(config.dots().filter(|dot| !published.contains(&dot.station_id)));
    stations.sort_by(|a, b| a.station_id.cmp(&b.station_id));
    WorldIndexDoc { schema: SCHEMA, catalog_generated_at, lines: config.lines.clone(), stations }
}

/// Reads `doc` the way a client will.
fn read_back(doc: &WorldIndexDoc) -> Result<WorldIndex, WorldIndexError> {
    WorldIndex::from_json_bytes(&json(doc)).map_err(|e| WorldIndexError::Invalid(e.to_string()))
}

/// The bytes to publish. Nothing a client would refuse gets signed.
pub fn sign(doc: &WorldIndexDoc, signer: &CatalogSigner) -> Result<Vec<u8>, WorldIndexError> {
    read_back(doc)?;
    let envelope = signer.sign_in(SigningDomain::World, &serde_json::to_value(doc).expect("world index types serialise"))?;
    let bytes = compressed_len(&envelope);
    if bytes > MAX_INDEX_BYTES {
        return Err(WorldIndexError::IndexTooLarge(bytes));
    }
    Ok(envelope)
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum VerifyWorldError {
    #[error(transparent)]
    Envelope(#[from] VerifyError),
    #[error("the signed document is not a world index: {0}")]
    Document(String),
    /// Genuine but superseded: a replayed index could bring a withdrawn station back.
    #[error("the world index is older than one already accepted")]
    Rollback,
}

/// The client-side check of `world/index.json`: a signature in the world
/// domain by a trusted key, a document `knz-core` reads, and no older than
/// `newest_ms`, the `catalog_generated_at` of the newest index accepted so far.
/// No two releases share a timestamp, so an equal one is that same index again.
pub fn verify(envelope: &[u8], trusted: &TrustedKeys, newest_ms: Option<UnixMillis>) -> Result<WorldIndex, VerifyWorldError> {
    let document: Value = verify_in(SigningDomain::World, envelope, trusted)?;
    let index = WorldIndex::from_json_bytes(&serde_json::to_vec(&document).expect("JSON serialises")).map_err(|e| VerifyWorldError::Document(e.to_string()))?;
    let generated_ms =
        parse_rfc3339(&index.catalog_generated_at).ok_or_else(|| VerifyWorldError::Document("catalog_generated_at is not a timestamp".to_owned()))?;
    if newest_ms.is_some_and(|newest_ms| generated_ms < newest_ms) {
        return Err(VerifyWorldError::Rollback);
    }
    Ok(index)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::clock::rfc3339;

    fn config() -> Value {
        json!({
            "lines": [{ "line_id": "aoba", "railway": "odpt.Railway:Synthetic.Aoba", "name": { "ja": "青葉線" }, "code": "A", "color_rgb": [0, 121, 194],
                "path_e7": [[[100_000_000, 450_000_000], [100_100_000, 450_000_000]]], "path_kind": "n02" }],
            "stations": [
                { "station_id": "aoba-east", "line_ids": ["aoba"], "station_codes": ["A02"], "dot": { "name": { "ja": "青葉東", "en": "Aoba East" }, "center_e7": [100_100_000, 450_000_000] } },
                { "station_id": "aoba-north", "aliases": ["あおばきた"], "line_ids": ["aoba"], "terrain_elev_m": 3.5 }
            ]
        })
    }

    fn parse(config: &Value) -> Result<WorldConfig, WorldIndexError> {
        WorldConfig::parse(&serde_json::to_vec(config).unwrap())
    }

    #[test]
    fn configuration_mistakes_are_caught_at_startup() {
        assert_eq!(parse(&json!({})).unwrap(), WorldConfig::default());
        assert_eq!(parse(&config()).unwrap().stations.len(), 2);
        for (path, bad) in [
            ("/stations/1/line_ids/0", json!("no-such-line")),
            ("/stations/1/station_id", json!("aoba-east")),
            ("/stations/1/aliases/0", json!(" ")),
            ("/stations/0/dot/center_e7/0", json!(100.5)),
            ("/stations/0/dot/center_e7/0", json!(1_900_000_000)),
            ("/lines/0/path_e7/0", json!([[0, 0]])),
            ("/lines/0/path_kind", json!("guess")),
        ] {
            let mut broken = config();
            *broken.pointer_mut(path).unwrap() = bad;
            assert!(matches!(parse(&broken), Err(WorldIndexError::Invalid(_))), "{path}");
        }
        let mut wordy = config();
        wordy["stations"][0]["aliases"] = json!(["あ".repeat(60)]);
        assert!(matches!(parse(&wordy), Err(WorldIndexError::StationTooLarge { limit: MAX_DOT_BYTES, .. })));
    }

    #[test]
    fn an_index_over_the_total_limit_is_not_signed() {
        let signer = CatalogSigner::ephemeral();
        let mut config = parse(&config()).unwrap();
        // A random walk does not compress.
        let mut rng = knz_core::testkit::Rng::new(7);
        config.lines[0].path_e7 = vec![(0..120_000).map(|_| [rng.below(1_000_000_000) as i32, rng.below(900_000_000) as i32]).collect()];
        let doc = build(rfc3339(0), Vec::new(), &config);
        assert!(matches!(sign(&doc, &signer), Err(WorldIndexError::IndexTooLarge(bytes)) if bytes > MAX_INDEX_BYTES));
    }

    #[test]
    fn bounds_always_enclose_an_area() {
        let ring = bounds_ring([10.0, 45.0, 10.001, 45.0]);
        assert_eq!(ring, [[100_000_000, 449_999_500], [100_010_000, 449_999_500], [100_010_000, 450_000_500], [100_000_000, 450_000_500]]);
        assert_eq!(bounds_ring([180.0, 90.0, 180.0, 90.0])[2], [1_800_000_000, 900_000_000]);
    }
}
