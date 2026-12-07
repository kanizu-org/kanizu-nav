//! `manifest.json` (v1.0 + additive v1.1 and v1.2) → validated [`Manifest`].
//!
//! Mirrors `schemas/manifest.v1.schema.json`. Unknown keys are ignored
//! (1.x is additive); missing required keys and out-of-range values are
//! typed [`PackageError::Schema`] errors naming the offending field.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::error::PackageError;
use crate::geo::{Anchor, Frame};
use crate::time::{parse_rfc3339, UnixMillis};

pub const MANIFEST_ENTRY: &str = "manifest.json";

/// A bilingual string. `en` falls back to `ja` when the package omits it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct L10n {
    pub ja: String,
    pub en: String,
}

impl L10n {
    pub fn new(ja: impl Into<String>, en: impl Into<String>) -> Self {
        Self { ja: ja.into(), en: en.into() }
    }

    pub fn same(text: impl Into<String>) -> Self {
        let ja = text.into();
        Self { en: ja.clone(), ja }
    }

    pub fn get(&self, locale: Locale) -> &str {
        match locale {
            Locale::Ja => &self.ja,
            Locale::En => &self.en,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    Ja,
    En,
}

/// `{ "ja": …, "en": … }`, a bare string, or absent — as found across
/// manifests, graph edges and POI indexes. Other locale keys are skipped.
#[derive(Debug, Clone)]
pub(crate) enum RawL10n {
    Text(String),
    Pair {
        ja: Option<String>,
        en: Option<String>,
        /// Schema 1.4: the name is a generic label ("Shop"), not a sign.
        generic: bool,
        /// Schema 1.4: some of the text is machine-translated.
        machine: bool,
    },
}

/// Hand-written rather than `#[serde(untagged)]`, which buffers every value
/// through serde's private `Content` tree and costs the web build its code.
impl<'de> Deserialize<'de> for RawL10n {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = RawL10n;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a string or a {ja, en} map")
            }
            fn visit_str<E>(self, v: &str) -> Result<RawL10n, E> {
                Ok(RawL10n::Text(v.to_owned()))
            }
            fn visit_string<E>(self, v: String) -> Result<RawL10n, E> {
                Ok(RawL10n::Text(v))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<RawL10n, A::Error> {
                let (mut ja, mut en, mut generic, mut machine) = (None, None, false, false);
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match &*key {
                        "ja" => ja = map.next_value()?,
                        "en" => en = map.next_value()?,
                        "_generic" => generic = map.next_value::<Flag>()?.0,
                        "_machine" => machine = map.next_value::<Flag>()?.0,
                        _ => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                    }
                }
                Ok(RawL10n::Pair { ja, en, generic, machine })
            }
        }
        deserializer.deserialize_any(V)
    }
}

struct Flag(bool);

impl<'de> Deserialize<'de> for Flag {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        de_flag(deserializer).map(Flag)
    }
}

/// `true`, a non-empty language list or a non-empty string read as set;
/// anything else (including `null` and shapes this reader predates) as unset.
fn de_flag<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    struct Flag;
    impl<'de> serde::de::Visitor<'de> for Flag {
        type Value = bool;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a flag")
        }
        fn visit_bool<E>(self, v: bool) -> Result<bool, E> {
            Ok(v)
        }
        fn visit_str<E>(self, v: &str) -> Result<bool, E> {
            Ok(!v.is_empty())
        }
        fn visit_unit<E>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_none<E>(self) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_i64<E>(self, _: i64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_u64<E>(self, _: u64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_f64<E>(self, _: f64) -> Result<bool, E> {
            Ok(false)
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<bool, A::Error> {
            let mut any = false;
            while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                any = true;
            }
            Ok(any)
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
            while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
            Ok(false)
        }
    }
    deserializer.deserialize_any(Flag)
}

impl RawL10n {
    /// `(generic, machine)` flags; both unset for a bare string.
    pub(crate) fn flags(&self) -> (bool, bool) {
        match self {
            Self::Text(_) => (false, false),
            Self::Pair { generic, machine, .. } => (*generic, *machine),
        }
    }

    /// True when no language carries any text.
    pub(crate) fn is_blank(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Pair { ja, en, .. } => ja.as_deref().unwrap_or("").is_empty() && en.as_deref().unwrap_or("").is_empty(),
        }
    }

    /// Same fallback chain as the web loader: `ja ← en ← fallback`, `en ← ja`.
    pub(crate) fn resolve(raw: Option<Self>, fallback: &str) -> L10n {
        let non_empty = |s: Option<String>| s.filter(|s| !s.is_empty());
        match raw {
            Some(Self::Text(text)) if !text.is_empty() => L10n::same(text),
            Some(Self::Pair { ja, en, .. }) => {
                let en = non_empty(en);
                let ja = non_empty(ja).or_else(|| en.clone()).unwrap_or_else(|| fallback.to_owned());
                L10n { en: en.unwrap_or_else(|| ja.clone()), ja }
            }
            _ => L10n::same(fallback),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SchemaVersion {
    pub major: u32,
    pub minor: u32,
}

impl SchemaVersion {
    /// Accepts exactly the schema pattern `^1\.(0|[1-9][0-9]*)$`.
    pub fn parse(entry: &str, raw: &str) -> Result<Self, PackageError> {
        let unsupported = || PackageError::UnsupportedSchemaVersion { entry: entry.to_owned(), found: raw.to_owned() };
        let minor = raw.strip_prefix("1.").ok_or_else(unsupported)?;
        let canonical = minor == "0" || (!minor.starts_with('0') && !minor.is_empty());
        if !canonical || !minor.bytes().all(|b| b.is_ascii_digit()) {
            return Err(unsupported());
        }
        Ok(Self { major: 1, minor: minor.parse().map_err(|_| unsupported())? })
    }

    /// v1.1 tightened three rules: `content_hash`, 64-byte STORE alignment,
    /// and stable connector `asset_id`s.
    pub fn is_v1_1_plus(self) -> bool {
        self.minor >= 1
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Floor {
    pub level_id: String,
    pub ordinal: i32,
    pub short_name: String,
    pub name: L10n,
    pub z_m: f64,
    pub display_order: Option<i32>,
    /// Operator namespace → that operator's wire/display codes for this level.
    pub external_codes: BTreeMap<String, Vec<String>>,
    pub glb_path: String,
    pub bbox_wgs84: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Entries {
    pub imdf_manifest: Option<String>,
    pub pmtiles_2d: Option<String>,
    pub tileset_3d: Option<String>,
    /// Pre-baked circulation mesh (v1.0 / v1.1; superseded by `circulation_spec`).
    pub circulation_glb: Option<String>,
    /// v1.2: parametric circulation specification JSON.
    pub circulation_spec: Option<String>,
    /// v1.2: mesh for the circulation polygons the spec cannot describe.
    pub circulation_fallback_glb: Option<String>,
    /// v1.2: instanced prop placements. Always comes with
    /// [`Manifest::asset_catalog_version`].
    pub prop_instances: Option<String>,
    pub context_glb: Option<String>,
    pub network_graph: String,
    pub poi_index: String,
    pub icon_atlas: Option<String>,
}

/// v1.2 GLB vertex and index encoding metadata. Every member is optional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MeshEncoding {
    /// Vertex attributes use `KHR_mesh_quantization`.
    pub quantized: Option<bool>,
    /// Buffer views use `EXT_meshopt_compression`.
    pub meshopt_compression: Option<bool>,
    /// Primitives are split to at most 65,535 vertices for 16-bit indices.
    pub index_16bit_chunks: Option<bool>,
    /// Interleaved vertex stride; a positive multiple of 4.
    pub vertex_stride_bytes: Option<u64>,
}

/// Which side riders stand on an escalator, where the station has a convention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalatorStandSide {
    Left,
    Right,
}

/// Schema 1.4 `manifest.conventions`: station etiquette hints. Every member is optional.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Conventions {
    pub escalator_stand_side: Option<EscalatorStandSide>,
}

/// Boundary portal stitching this package to an adjacent station package.
#[derive(Debug, Clone, Serialize)]
pub struct Portal {
    pub id: String,
    pub level_id: String,
    pub lon: f64,
    pub lat: f64,
    pub z_m: f64,
    pub target_station_id: Option<String>,
    pub name: Option<L10n>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Manifest {
    pub schema_version: SchemaVersion,
    pub station_id: String,
    pub name: L10n,
    pub generated_at: Option<String>,
    pub generated_at_unix_ms: Option<UnixMillis>,
    /// `sha256:<64 hex>`; optional in 1.0, required in 1.1+.
    pub content_hash: Option<String>,
    pub frame: Frame,
    /// The literal `manifest.frame`, when declared.
    pub frame_declared: Option<String>,
    pub vertical_datum: Option<String>,
    pub anchor: Anchor,
    /// Sorted bottom-up: `z_m`, then `display_order ?? ordinal`.
    pub floors: Vec<Floor>,
    pub entries: Entries,
    /// v1.2: the app-bundled prop catalog `entries.prop_instances` draws
    /// from, e.g. `stanavi-props-v1`.
    pub asset_catalog_version: Option<String>,
    /// v1.2: how the package's GLB payloads are encoded.
    pub mesh_encoding: Option<MeshEncoding>,
    /// Entry path → `sha256:<64 hex>`.
    pub checksums: BTreeMap<String, String>,
    pub portals: Vec<Portal>,
    pub credits: Vec<String>,
    pub conventions: Conventions,
}

#[derive(Deserialize)]
struct RawManifest {
    schema_version: String,
    station_id: String,
    name: RawName,
    generated_at: Option<String>,
    content_hash: Option<String>,
    frame: Option<String>,
    vertical_datum: Option<String>,
    anchor: RawAnchor,
    floors: Vec<RawFloor>,
    entries: RawEntries,
    asset_catalog_version: Option<String>,
    mesh_encoding: Option<MeshEncoding>,
    #[serde(default)]
    checksums: BTreeMap<String, String>,
    #[serde(default)]
    portals: Vec<RawPortal>,
    #[serde(default)]
    credits: Vec<String>,
    #[serde(default, deserialize_with = "de_conventions")]
    conventions: Conventions,
}

/// `manifest.conventions`: a map, or `null` for none. Unknown members and
/// stand sides this reader predates are skipped.
fn de_conventions<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Conventions, D::Error> {
    struct V;
    impl<'de> serde::de::Visitor<'de> for V {
        type Value = Conventions;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a conventions map")
        }
        fn visit_unit<E>(self) -> Result<Conventions, E> {
            Ok(Conventions::default())
        }
        fn visit_none<E>(self) -> Result<Conventions, E> {
            Ok(Conventions::default())
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Conventions, A::Error> {
            let mut out = Conventions::default();
            while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                if key == "escalator_stand_side" {
                    out.escalator_stand_side = match map.next_value::<Option<std::borrow::Cow<'de, str>>>()?.as_deref() {
                        Some("left") => Some(EscalatorStandSide::Left),
                        Some("right") => Some(EscalatorStandSide::Right),
                        _ => None,
                    };
                } else {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(out)
        }
    }
    deserializer.deserialize_any(V)
}

#[derive(Deserialize)]
struct RawName {
    ja: String,
    en: Option<String>,
}

#[derive(Deserialize)]
struct RawAnchor {
    lon: f64,
    lat: f64,
    elev_m: f64,
}

#[derive(Deserialize)]
struct RawFloor {
    level_id: String,
    ordinal: i32,
    short_name: String,
    name: Option<RawL10n>,
    z_m: f64,
    display_order: Option<i32>,
    #[serde(default)]
    external_codes: BTreeMap<String, Vec<String>>,
    glb_path: String,
    bbox_wgs84: Option<[f64; 4]>,
}

#[derive(Deserialize)]
struct RawEntries {
    imdf_manifest: Option<String>,
    pmtiles_2d: Option<String>,
    tileset_3d: Option<String>,
    circulation_glb: Option<String>,
    circulation_spec: Option<String>,
    circulation_fallback_glb: Option<String>,
    prop_instances: Option<String>,
    context_glb: Option<String>,
    network_graph: String,
    poi_index: String,
    icon_atlas: Option<String>,
}

#[derive(Deserialize)]
struct RawPortal {
    id: String,
    level_id: String,
    lon: f64,
    lat: f64,
    z_m: f64,
    target_station_id: Option<String>,
    name: Option<RawL10n>,
}

pub(crate) fn is_sha256_tag(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

/// `^[a-z0-9-]+-v[0-9]+$`.
fn is_catalog_version(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = b.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    let Some(name) = b.len().checked_sub(digits + 2).map(|n| &b[..n]) else { return false };
    digits > 0 && b[name.len()..].starts_with(b"-v") && !name.is_empty() && name.iter().all(|&c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

fn check_lon_lat(field: &str, lon: f64, lat: f64) -> Result<(), PackageError> {
    if !(-180.0..=180.0).contains(&lon) || !(-90.0..=90.0).contains(&lat) {
        return Err(PackageError::schema(MANIFEST_ENTRY, format!("{field}: lon/lat out of range")));
    }
    Ok(())
}

impl Manifest {
    pub fn parse(bytes: &[u8]) -> Result<Self, PackageError> {
        let raw: RawManifest = serde_json::from_slice(bytes).map_err(|e| json_error(MANIFEST_ENTRY, &e))?;
        let fail = |message: &str| Err(PackageError::schema(MANIFEST_ENTRY, message));

        let schema_version = SchemaVersion::parse(MANIFEST_ENTRY, &raw.schema_version)?;
        if raw.station_id.is_empty() {
            return fail("station_id: must not be empty");
        }
        match &raw.content_hash {
            Some(hash) if !is_sha256_tag(hash) => return fail("content_hash: must be \"sha256:<64 hex chars>\""),
            None if schema_version.is_v1_1_plus() => return Err(PackageError::MissingContentHash),
            _ => {}
        }
        if let Some((path, _)) = raw.checksums.iter().find(|(_, sum)| !is_sha256_tag(sum)) {
            return Err(PackageError::schema(MANIFEST_ENTRY, format!("checksums.{path}: must be \"sha256:<64 hex chars>\"")));
        }

        check_lon_lat("anchor", raw.anchor.lon, raw.anchor.lat)?;
        if !raw.anchor.elev_m.is_finite() {
            return fail("anchor.elev_m: must be finite");
        }
        let frame = Frame::parse(raw.frame.as_deref())?;

        if raw.floors.is_empty() {
            return fail("floors: at least one floor is required");
        }
        let mut floors = Vec::with_capacity(raw.floors.len());
        for (i, f) in raw.floors.into_iter().enumerate() {
            if f.level_id.is_empty() || f.short_name.is_empty() || f.glb_path.is_empty() {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("floors.{i}: level_id, short_name and glb_path must not be empty")));
            }
            if !f.z_m.is_finite() {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("floors.{i}.z_m: must be finite")));
            }
            floors.push(Floor {
                name: RawL10n::resolve(f.name, &f.short_name),
                level_id: f.level_id,
                ordinal: f.ordinal,
                short_name: f.short_name,
                z_m: f.z_m,
                display_order: f.display_order,
                external_codes: f.external_codes,
                glb_path: f.glb_path,
                bbox_wgs84: f.bbox_wgs84,
            });
        }
        // Primary key z_m; `display_order` (v1.1) breaks ties between floors
        // sharing an ordinal (M2F vs 2F). The trailing keys only pin a total order.
        floors.sort_by(|a, b| {
            a.z_m
                .total_cmp(&b.z_m)
                .then_with(|| a.display_order.unwrap_or(a.ordinal).cmp(&b.display_order.unwrap_or(b.ordinal)))
                .then_with(|| a.ordinal.cmp(&b.ordinal))
                .then_with(|| a.level_id.cmp(&b.level_id))
        });

        if raw.entries.network_graph.is_empty() || raw.entries.poi_index.is_empty() {
            return fail("entries: network_graph and poi_index must not be empty");
        }
        for (field, path) in [
            ("circulation_spec", &raw.entries.circulation_spec),
            ("circulation_fallback_glb", &raw.entries.circulation_fallback_glb),
            ("prop_instances", &raw.entries.prop_instances),
        ] {
            if path.as_deref() == Some("") {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("entries.{field}: must not be empty")));
            }
        }
        match (&raw.entries.prop_instances, &raw.asset_catalog_version) {
            (Some(_), None) => return fail("asset_catalog_version: required when entries.prop_instances is present"),
            (_, Some(version)) if !is_catalog_version(version) => return fail("asset_catalog_version: must match ^[a-z0-9-]+-v[0-9]+$"),
            _ => {}
        }
        if let Some(stride) = raw.mesh_encoding.and_then(|m| m.vertex_stride_bytes) {
            if stride < 4 || stride % 4 != 0 {
                return fail("mesh_encoding.vertex_stride_bytes: must be a positive multiple of 4");
            }
        }

        let mut portals = Vec::with_capacity(raw.portals.len());
        for (i, p) in raw.portals.into_iter().enumerate() {
            if p.id.is_empty() || p.level_id.is_empty() {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("portals.{i}: id and level_id must not be empty")));
            }
            check_lon_lat(&format!("portals.{i}"), p.lon, p.lat)?;
            if !p.z_m.is_finite() {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("portals.{i}.z_m: must be finite")));
            }
            portals.push(Portal {
                name: p.name.map(|n| RawL10n::resolve(Some(n), &p.id)),
                id: p.id,
                level_id: p.level_id,
                lon: p.lon,
                lat: p.lat,
                z_m: p.z_m,
                target_station_id: p.target_station_id,
            });
        }

        let en = raw.name.en.filter(|s| !s.is_empty()).unwrap_or_else(|| raw.name.ja.clone());
        Ok(Self {
            schema_version,
            name: L10n { ja: raw.name.ja, en },
            station_id: raw.station_id,
            generated_at_unix_ms: raw.generated_at.as_deref().and_then(parse_rfc3339),
            generated_at: raw.generated_at,
            content_hash: raw.content_hash,
            frame,
            frame_declared: raw.frame,
            vertical_datum: raw.vertical_datum,
            anchor: Anchor { lon: raw.anchor.lon, lat: raw.anchor.lat, elev_m: raw.anchor.elev_m },
            floors,
            entries: Entries {
                imdf_manifest: raw.entries.imdf_manifest,
                pmtiles_2d: raw.entries.pmtiles_2d,
                tileset_3d: raw.entries.tileset_3d,
                circulation_glb: raw.entries.circulation_glb,
                circulation_spec: raw.entries.circulation_spec,
                circulation_fallback_glb: raw.entries.circulation_fallback_glb,
                prop_instances: raw.entries.prop_instances,
                context_glb: raw.entries.context_glb,
                network_graph: raw.entries.network_graph,
                poi_index: raw.entries.poi_index,
                icon_atlas: raw.entries.icon_atlas,
            },
            asset_catalog_version: raw.asset_catalog_version,
            mesh_encoding: raw.mesh_encoding,
            checksums: raw.checksums,
            portals,
            credits: raw.credits,
            conventions: raw.conventions,
        })
    }
}

impl Manifest {
    /// Every archive member this manifest points at: the graph, the POI
    /// index, each floor mesh and every optional entry. A floor mesh shared
    /// by several levels appears once per level.
    pub fn referenced_paths(&self) -> Vec<&str> {
        let e = &self.entries;
        let mut paths = vec![e.network_graph.as_str(), e.poi_index.as_str()];
        paths.extend(self.floors.iter().map(|f| f.glb_path.as_str()));
        paths.extend(
            [
                &e.imdf_manifest,
                &e.pmtiles_2d,
                &e.tileset_3d,
                &e.circulation_glb,
                &e.circulation_spec,
                &e.circulation_fallback_glb,
                &e.prop_instances,
                &e.context_glb,
                &e.icon_atlas,
            ]
            .into_iter()
            .filter_map(|p| p.as_deref()),
        );
        paths
    }
}

/// serde's "missing field" / "invalid type" errors are schema violations;
/// everything else is malformed JSON.
pub(crate) fn json_error(entry: &str, e: &serde_json::Error) -> PackageError {
    if e.is_data() {
        PackageError::Schema { entry: entry.to_owned(), message: e.to_string() }
    } else {
        PackageError::Json { entry: entry.to_owned(), message: e.to_string() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_version_pattern() {
        assert_eq!(SchemaVersion::parse("m", "1.0").unwrap(), SchemaVersion { major: 1, minor: 0 });
        assert_eq!(SchemaVersion::parse("m", "1.12").unwrap().minor, 12);
        for bad in ["2.0", "1", "1.", "1.01", "1.x", "v1.0", "1.0.0", ""] {
            assert!(SchemaVersion::parse("m", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn catalog_version_pattern() {
        for good in ["stanavi-props-v1", "a-v0", "x-1-v12", "a--v3"] {
            assert!(is_catalog_version(good), "{good}");
        }
        for bad in ["stanavi-props", "-v1", "Stanavi-v1", "props-v", "props-v1a", "props_v1", ""] {
            assert!(!is_catalog_version(bad), "{bad}");
        }
    }

    #[test]
    fn l10n_fallback_chain() {
        let pair = |ja: Option<&str>, en: Option<&str>| RawL10n::Pair { ja: ja.map(Into::into), en: en.map(Into::into), generic: false, machine: false };
        assert_eq!(RawL10n::resolve(Some(pair(Some("改札"), None)), "x"), L10n::new("改札", "改札"));
        assert_eq!(RawL10n::resolve(Some(pair(None, Some("Gate"))), "x"), L10n::new("Gate", "Gate"));
        assert_eq!(RawL10n::resolve(Some(pair(None, None)), "x"), L10n::same("x"));
        assert_eq!(RawL10n::resolve(Some(RawL10n::Text("A".into())), "x"), L10n::same("A"));
        assert_eq!(RawL10n::resolve(None, "x"), L10n::same("x"));
    }

    #[test]
    fn l10n_generic_and_machine_flags() {
        let parse = |s: &str| serde_json::from_str::<RawL10n>(s).unwrap();
        assert_eq!(parse(r#""店舗""#).flags(), (false, false));
        assert_eq!(parse(r#"{"ja":"店舗","en":"Shop"}"#).flags(), (false, false));
        assert_eq!(parse(r#"{"ja":"店舗","en":"Shop","_generic":true}"#).flags(), (true, false));
        assert_eq!(parse(r#"{"ja":"店舗","en":"Shop","_machine":["en"]}"#).flags(), (false, true));
        assert_eq!(parse(r#"{"ja":"店舗","_generic":false,"_machine":"en"}"#).flags(), (false, true));
        assert_eq!(parse(r#"{"ja":"店舗","_generic":null,"_machine":[]}"#).flags(), (false, false));
        assert_eq!(parse(r#"{"ja":"店舗","_generic":{"why":1},"_machine":3}"#).flags(), (false, false));
        assert_eq!(RawL10n::resolve(Some(parse(r#"{"ja":"店舗","_generic":true}"#)), "x"), L10n::same("店舗"));
        assert!(parse(r#"{"ja":"","en":null}"#).is_blank());
        assert!(parse("\"\"").is_blank());
        assert!(!parse(r#"{"en":"A"}"#).is_blank());
    }
}
