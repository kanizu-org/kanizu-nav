use std::{collections::HashSet, str::FromStr};

use serde::{de::Error, Deserialize, Deserializer};

use crate::time::parse_rfc3339;

// Serde's default struct reader also accepts positional arrays. Require an
// object first, then use the derived reader for field and duplicate checks.
macro_rules! object_only {
    ($($ty:ident),+) => {$(
        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                struct Object;
                impl<'de> serde::de::Visitor<'de> for Object {
                    type Value = $ty;
                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        f.write_str(concat!(stringify!($ty), " object"))
                    }
                    fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<$ty, M::Error> {
                        $ty::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    }
                }
                d.deserialize_map(Object)
            }
        }
    )+};
}

object_only!(LocalizedName, WorldLine, WorldStation, WorldShell, WorldExit, WorldFacility, IndexDocument, WorldBase);

/// Longitude, latitude in ten-millionths of a degree (in that order).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize)]
#[serde(try_from = "[i32; 2]")]
pub struct PointE7(pub i32, pub i32);

impl TryFrom<[i32; 2]> for PointE7 {
    type Error = &'static str;

    fn try_from([lon, lat]: [i32; 2]) -> Result<Self, Self::Error> {
        if lon.unsigned_abs() > 1_800_000_000 || lat.unsigned_abs() > 900_000_000 {
            return Err("point_e7 outside WGS84 bounds");
        }
        Ok(Self(lon, lat))
    }
}

impl PointE7 {
    pub fn lon_lat(self) -> [f64; 2] {
        [f64::from(self.0) / 1e7, f64::from(self.1) / 1e7]
    }
}

fn text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let s = String::deserialize(d)?;
    if s.trim().is_empty() {
        return Err(D::Error::custom("empty world index string"));
    }
    Ok(s)
}

// English may be omitted, not explicitly null.
fn english<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    text(d).map(Some)
}

#[derive(Clone, Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct LocalizedName {
    #[serde(deserialize_with = "text")]
    pub ja: String,
    #[serde(default, deserialize_with = "english")]
    pub en: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub enum PathKind {
    N02,
    StationToStation,
}

impl TryFrom<String> for PathKind {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "n02" => Ok(Self::N02),
            "station_to_station" => Ok(Self::StationToStation),
            _ => Err("unknown path_kind"),
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct WorldLine {
    #[serde(deserialize_with = "text")]
    pub line_id: String,
    #[serde(deserialize_with = "text")]
    pub railway: String,
    pub name: LocalizedName,
    #[serde(deserialize_with = "text")]
    pub code: String,
    pub color_rgb: [u8; 3],
    pub path_e7: Vec<Vec<PointE7>>,
    pub path_kind: PathKind,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct WorldShell {
    pub ring: usize,
    pub bottom_mm: i32,
    pub top_mm: i32,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct WorldExit {
    pub node_id: u32,
    pub name: LocalizedName,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct WorldFacility {
    #[serde(deserialize_with = "text")]
    pub poi_id: String,
    #[serde(deserialize_with = "text")]
    pub category: String,
    #[serde(deserialize_with = "text")]
    pub level_id: String,
    pub name: LocalizedName,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct WorldStation {
    #[serde(deserialize_with = "text")]
    pub station_id: String,
    pub name: LocalizedName,
    pub aliases: Vec<String>,
    pub center_e7: PointE7,
    pub line_ids: Vec<String>,
    pub station_codes: Vec<String>,
    pub footprint_e7: Vec<Vec<PointE7>>,
    pub shell: Vec<WorldShell>,
    pub exits: Vec<WorldExit>,
    pub facilities: Vec<WorldFacility>,
    pub indoor: bool,
    pub car_advice: bool,
}

impl WorldStation {
    fn validate(&self, lines: &HashSet<&str>) -> Result<(), &'static str> {
        if self.aliases.iter().chain(&self.station_codes).any(|s| s.trim().is_empty()) {
            return Err("empty alias or station code");
        }
        let mut seen = HashSet::new();
        if self.line_ids.iter().any(|id| !lines.contains(id.as_str()) || !seen.insert(id)) {
            return Err("unknown or duplicate station line");
        }
        if self.indoor && self.footprint_e7.is_empty() {
            return Err("missing indoor footprint");
        }
        if !self.indoor && (self.car_advice || !self.exits.is_empty() || !self.facilities.is_empty()) {
            return Err("indoor content on a dot station");
        }
        if self.facilities.len() > 80 {
            return Err("more than 80 facilities");
        }
        if self.footprint_e7.iter().map(Vec::len).sum::<usize>() > 64 {
            return Err("more than 64 footprint vertices");
        }
        for ring in &self.footprint_e7 {
            if ring.len() < 3 || ring.iter().enumerate().any(|(i, p)| ring[..i].contains(p)) {
                return Err("expected an open footprint ring with distinct vertices");
            }
        }
        if self.shell.iter().any(|s| s.ring >= self.footprint_e7.len()) {
            return Err("unknown shell ring");
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "IndexDocument")]
pub struct WorldIndex {
    pub catalog_generated_at: String,
    pub lines: Vec<WorldLine>,
    pub stations: Vec<WorldStation>,
}

#[derive(Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
struct IndexDocument {
    schema: String,
    catalog_generated_at: String,
    lines: Vec<WorldLine>,
    stations: Vec<WorldStation>,
}

impl TryFrom<IndexDocument> for WorldIndex {
    type Error = &'static str;

    fn try_from(doc: IndexDocument) -> Result<Self, Self::Error> {
        if doc.schema != "world-index.v1" || parse_rfc3339(&doc.catalog_generated_at).is_none() {
            return Err("invalid world-index.v1 schema or catalog timestamp");
        }
        let mut lines = HashSet::new();
        for line in &doc.lines {
            if !lines.insert(line.line_id.as_str()) {
                return Err("duplicate line_id");
            }
            if line.path_e7.is_empty() || line.path_e7.iter().any(|path| path.len() < 2) {
                return Err("missing or short line path");
            }
        }
        let mut stations = HashSet::new();
        for station in &doc.stations {
            if !stations.insert(&station.station_id) {
                return Err("duplicate station_id");
            }
            station.validate(&lines)?;
        }
        Ok(Self { catalog_generated_at: doc.catalog_generated_at, lines: doc.lines, stations: doc.stations })
    }
}

impl WorldIndex {
    pub fn from_json_bytes(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes)
    }
}

impl FromStr for WorldIndex {
    type Err = serde_json::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_json_bytes(s.as_bytes())
    }
}

#[derive(Debug, Deserialize)]
#[serde(remote = "Self", deny_unknown_fields)]
pub struct WorldBase {
    #[serde(deserialize_with = "base_schema")]
    pub schema: String,
    #[serde(deserialize_with = "text")]
    pub attribution_id: String,
    #[serde(deserialize_with = "geometry::<3, _>")]
    pub coast_e7: Vec<Vec<PointE7>>,
    #[serde(deserialize_with = "geometry::<3, _>")]
    pub water_e7: Vec<Vec<PointE7>>,
    #[serde(deserialize_with = "geometry::<2, _>")]
    pub rivers_e7: Vec<Vec<PointE7>>,
    #[serde(deserialize_with = "geometry::<2, _>")]
    pub wards_e7: Vec<Vec<PointE7>>,
}

fn base_schema<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let schema = String::deserialize(d)?;
    if schema != "world-base.v1" {
        return Err(D::Error::custom("expected world-base.v1"));
    }
    Ok(schema)
}

fn geometry<'de, const MIN: usize, D: Deserializer<'de>>(d: D) -> Result<Vec<Vec<PointE7>>, D::Error> {
    let paths = Vec::<Vec<PointE7>>::deserialize(d)?;
    if paths.iter().any(|path| path.len() < MIN) {
        return Err(D::Error::custom("short world base geometry"));
    }
    Ok(paths)
}

impl WorldBase {
    pub fn from_json_bytes(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes)
    }
}
