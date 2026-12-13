//! `manifest.json` (v1.0 + additive v1.1 and v1.2) → validated [`Manifest`].
//!
//! Mirrors `schemas/manifest.v1.schema.json`. Unknown keys are ignored
//! (1.x is additive); missing required keys and out-of-range values are
//! typed [`PackageError::Schema`] errors naming the offending field.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::l10n::{machine_bit_of, CompactL10n, Lang, MACHINE_ALL, SLOT_KEYS};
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
            Locale::En | Locale::ZhHant | Locale::ZhHans | Locale::Ko => &self.en,
        }
    }
}

/// Guidance and UI locale across the five BCP-47 languages the core ships.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Locale {
    #[default]
    Ja,
    En,
    ZhHant,
    ZhHans,
    Ko,
}

impl Locale {
    pub const ALL: [Locale; 5] = [Locale::Ja, Locale::En, Locale::ZhHant, Locale::ZhHans, Locale::Ko];

    /// Canonical BCP-47 tag: `ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`.
    pub fn tag(self) -> &'static str {
        self.as_lang().tag()
    }

    /// Parses a BCP-47 tag leniently (`zh-TW`/`zh-HK`/`zh-MO` → `ZhHant`,
    /// `zh-CN`/`zh-SG`/`zh` → `ZhHans`, `ko` → `Ko`, `ja`/empty → `Ja`,
    /// anything else → `En`).
    pub fn parse(tag: &str) -> Self {
        Lang::parse(tag).locale()
    }

    pub fn as_lang(self) -> Lang {
        Lang::from(self)
    }
}

impl Serialize for Locale {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.tag())
    }
}

impl<'de> Deserialize<'de> for Locale {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let tag = std::borrow::Cow::<'de, str>::deserialize(deserializer)?;
        Ok(Locale::parse(&tag))
    }
}

/// `{ "ja": …, "en": …, "zh-Hant": …, … }`, a bare string, or absent — as
/// found across manifests, graph edges and POI indexes. Unknown keys are skipped.
#[derive(Debug, Clone)]
pub(crate) enum RawL10n {
    Text(String),
    Map(Box<RawMap>),
}

/// A schema 1.4 `LocalizedText` as read: one optional text per slot
/// (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`, `ja-Hira`) and its provenance.
#[derive(Debug, Clone, Default)]
pub(crate) struct RawMap {
    slots: [Option<String>; 6],
    /// `_generic`: a generic label ("Shop"), not a sign.
    generic: bool,
    /// `_fallback: ["ja"]`: the `ja` text is not the Japanese name.
    ja_fallback: bool,
    /// `_machine`: [`CompactL10n`] machine bits of the keys a machine wrote.
    machine: u8,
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
                let mut raw = RawMap::default();
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match &*key {
                        "_generic" => raw.generic = map.next_value::<Flag>()?.0,
                        "_fallback" => raw.ja_fallback = map.next_value::<JaFallback>()?.0,
                        "_machine" => raw.machine = map.next_value::<MachineKeys>()?.0,
                        key => match SLOT_KEYS.iter().position(|k| *k == key) {
                            Some(i) => raw.slots[i] = map.next_value::<SlotText>()?.0,
                            None => {
                                map.next_value::<serde::de::IgnoredAny>()?;
                            }
                        },
                    }
                }
                Ok(RawL10n::Map(Box::new(raw)))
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

/// `_fallback`: `true`, `"ja"`, or a list of keys that holds `"ja"` marks
/// the `ja` text as not Japanese; a list naming only other keys does not.
struct JaFallback(bool);

impl<'de> Deserialize<'de> for JaFallback {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(NamesJa { list: false }).map(JaFallback)
    }
}

/// Whether a `_fallback` value names `ja`; inside a list only the string
/// `"ja"` does.
#[derive(Clone, Copy)]
struct NamesJa {
    list: bool,
}

impl<'de> serde::de::DeserializeSeed<'de> for NamesJa {
    type Value = bool;
    fn deserialize<D: serde::Deserializer<'de>>(self, deserializer: D) -> Result<bool, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> serde::de::Visitor<'de> for NamesJa {
    type Value = bool;
    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a fallback flag or key list")
    }
    fn visit_bool<E>(self, v: bool) -> Result<bool, E> {
        Ok(v && !self.list)
    }
    fn visit_str<E>(self, v: &str) -> Result<bool, E> {
        Ok(v == "ja")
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
        let mut ja = false;
        while let Some(names) = seq.next_element_seed(NamesJa { list: true })? {
            ja |= names;
        }
        Ok(ja)
    }
    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<bool, A::Error> {
        while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
        Ok(false)
    }
}

/// `_machine`: a list of the keys a machine wrote, one key, or `true` for
/// all of them (shapes earlier writers used); anything else is none.
struct MachineKeys(u8);

impl<'de> Deserialize<'de> for MachineKeys {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = MachineKeys;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("machine-written keys")
            }
            fn visit_bool<E>(self, v: bool) -> Result<MachineKeys, E> {
                Ok(MachineKeys(if v { MACHINE_ALL } else { 0 }))
            }
            fn visit_str<E>(self, v: &str) -> Result<MachineKeys, E> {
                Ok(MachineKeys(match machine_bit_of(v) {
                    0 if !v.is_empty() => MACHINE_ALL,
                    bit => bit,
                }))
            }
            fn visit_unit<E>(self) -> Result<MachineKeys, E> {
                Ok(MachineKeys(0))
            }
            fn visit_none<E>(self) -> Result<MachineKeys, E> {
                Ok(MachineKeys(0))
            }
            fn visit_i64<E>(self, _: i64) -> Result<MachineKeys, E> {
                Ok(MachineKeys(0))
            }
            fn visit_u64<E>(self, _: u64) -> Result<MachineKeys, E> {
                Ok(MachineKeys(0))
            }
            fn visit_f64<E>(self, _: f64) -> Result<MachineKeys, E> {
                Ok(MachineKeys(0))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<MachineKeys, A::Error> {
                let mut bits = 0;
                while let Some(key) = seq.next_element::<ListedKey>()? {
                    bits |= key.0;
                }
                Ok(MachineKeys(bits))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<MachineKeys, A::Error> {
                while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
                Ok(MachineKeys(0))
            }
        }
        deserializer.deserialize_any(V)
    }
}
/// A slot's text; a shape this reader predates (a map, a number) reads as absent.
struct SlotText(Option<String>);

impl<'de> Deserialize<'de> for SlotText {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = SlotText;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a string")
            }
            fn visit_str<E>(self, v: &str) -> Result<SlotText, E> {
                Ok(SlotText(Some(v.to_owned())))
            }
            fn visit_string<E>(self, v: String) -> Result<SlotText, E> {
                Ok(SlotText(Some(v)))
            }
            fn visit_bool<E>(self, _: bool) -> Result<SlotText, E> {
                Ok(SlotText(None))
            }
            fn visit_unit<E>(self) -> Result<SlotText, E> {
                Ok(SlotText(None))
            }
            fn visit_none<E>(self) -> Result<SlotText, E> {
                Ok(SlotText(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<SlotText, E> {
                Ok(SlotText(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<SlotText, E> {
                Ok(SlotText(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<SlotText, E> {
                Ok(SlotText(None))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<SlotText, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(SlotText(None))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<SlotText, A::Error> {
                while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
                Ok(SlotText(None))
            }
        }
        deserializer.deserialize_any(V)
    }
}

/// One `_machine` list element: a known key's bit, else `0`.
struct ListedKey(u8);

impl<'de> Deserialize<'de> for ListedKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = ListedKey;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a key")
            }
            fn visit_str<E>(self, v: &str) -> Result<ListedKey, E> {
                Ok(ListedKey(machine_bit_of(v)))
            }
            fn visit_bool<E>(self, _: bool) -> Result<ListedKey, E> {
                Ok(ListedKey(0))
            }
            fn visit_unit<E>(self) -> Result<ListedKey, E> {
                Ok(ListedKey(0))
            }
            fn visit_i64<E>(self, _: i64) -> Result<ListedKey, E> {
                Ok(ListedKey(0))
            }
            fn visit_u64<E>(self, _: u64) -> Result<ListedKey, E> {
                Ok(ListedKey(0))
            }
            fn visit_f64<E>(self, _: f64) -> Result<ListedKey, E> {
                Ok(ListedKey(0))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<ListedKey, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(ListedKey(0))
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<ListedKey, A::Error> {
                while map.next_entry::<serde::de::IgnoredAny, serde::de::IgnoredAny>()?.is_some() {}
                Ok(ListedKey(0))
            }
        }
        deserializer.deserialize_any(V)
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
            Self::Map(m) => (m.generic, m.machine != 0),
        }
    }

    /// True when no display language carries any text.
    pub(crate) fn is_blank(&self) -> bool {
        match self {
            Self::Text(text) => text.is_empty(),
            Self::Map(m) => m.slots[..5].iter().all(|s| s.as_deref().unwrap_or("").is_empty()),
        }
    }

    /// Same fallback chain as the web loader: `ja ← en ← fallback`, `en ← ja`.
    #[cfg(test)]
    pub(crate) fn resolve(raw: Option<Self>, fallback: &str) -> L10n {
        let compact = Self::compact(raw, fallback);
        L10n::new(compact.ja(), compact.en())
    }

    /// Every language, packed: `ja ← en ← fallback`. A `ja` taken from
    /// another language is flagged as not the Japanese name.
    pub(crate) fn compact(raw: Option<Self>, fallback: &str) -> CompactL10n {
        let mut m = match raw {
            Some(Self::Text(text)) if !text.is_empty() => return CompactL10n::same(&text),
            Some(Self::Map(m)) => *m,
            _ => return CompactL10n::same(fallback),
        };
        fn text(s: &Option<String>) -> Option<&str> {
            s.as_deref().filter(|s| !s.is_empty())
        }
        let mut flags = u8::from(m.generic) | u8::from(m.ja_fallback) << 1 | m.machine;
        if text(&m.slots[0]).is_none() {
            let stand_in = text(&m.slots[1]).or_else(|| m.slots[2..5].iter().find_map(text)).unwrap_or(fallback).to_owned();
            m.slots[0] = Some(stand_in);
            if !m.generic {
                flags |= 1 << 1;
            }
        }
        let slot = |i: usize| m.slots[i].as_deref().unwrap_or("");
        CompactL10n::from_slots([slot(0), slot(1), slot(2), slot(3), slot(4), slot(5)], flags)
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

/// How a floor's `z_m` elevation was determined (optional manifest metadata).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ElevationSource {
    #[default]
    Unknown,
    Estimated,
    Surveyed,
    /// Read from the altitudes of the source network's links (schema 1.4):
    /// neither surveyed nor estimated by the producer.
    SourceNetwork,
}

impl ElevationSource {
    #[inline(never)]
    pub(crate) fn parse(raw: Option<&str>) -> Self {
        match raw.map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("estimated") => Self::Estimated,
            Some(s) if s.eq_ignore_ascii_case("surveyed") || s.eq_ignore_ascii_case("measured") || s.eq_ignore_ascii_case("blueprint") => Self::Surveyed,
            Some(s) if s.eq_ignore_ascii_case("source_network") => Self::SourceNetwork,
            _ => Self::Unknown,
        }
    }

    pub fn is_unknown(&self) -> bool {
        *self == Self::Unknown
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Floor {
    pub level_id: String,
    pub ordinal: i32,
    pub short_name: String,
    pub name: CompactL10n,
    /// Schema 1.4: the [`Building`] this level belongs to.
    pub building_id: Option<String>,
    pub z_m: f64,
    #[serde(skip_serializing_if = "ElevationSource::is_unknown")]
    pub elevation_source: ElevationSource,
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
    /// v1.4: per-connector 3D cutaway camera & stop specifications JSON.
    pub connector_views: Option<String>,
    /// v1.2: mesh for the circulation polygons the spec cannot describe.
    pub circulation_fallback_glb: Option<String>,
    /// v1.2: instanced prop placements. Always comes with
    /// [`Manifest::asset_catalog_version`].
    pub prop_instances: Option<String>,
    pub context_glb: Option<String>,
    /// Kanizu `--ground` export: the outdoor streetscape around the station,
    /// one glTF node per spatial chunk, in the package frame.
    pub context_ground_glb: Option<String>,
    /// Kanizu `--ground` export: the outdoor surfaces as an RFC 7946
    /// `FeatureCollection` for the 2D background plan.
    pub context_plan_geojson: Option<String>,
    /// Optional outdoor streetscape props JSON (`context/props.json`).
    pub context_props: Option<String>,
    /// Optional building name labels (`context/labels.geojson`), present only
    /// when the package has some; see [`crate::package::context_labels`].
    pub context_labels: Option<String>,
    pub network_graph: String,
    pub poi_index: String,
    pub icon_atlas: Option<String>,
}

/// `manifest.context_ground`: how the background streetscape is chunked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ContextGround {
    pub glb: String,
    /// The ground never joins a storey's slab mask or slab bounds.
    #[serde(default = "default_true")]
    pub slab_mask_excluded: bool,
    #[serde(default)]
    pub chunk_size_m: f64,
    #[serde(default)]
    pub chunks: Vec<GroundChunk>,
}

/// One spatial chunk of [`ContextGround`]: its glTF node and package-frame bounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GroundChunk {
    pub node: String,
    pub min: [f64; 3],
    pub max: [f64; 3],
}

fn default_true() -> bool {
    true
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
    pub name: Option<CompactL10n>,
}

/// Schema 1.4 `manifest.buildings`: one named building.
#[derive(Debug, Clone, Serialize)]
pub struct Building {
    pub building_id: String,
    pub name: CompactL10n,
}

#[derive(Debug, Clone, Serialize)]
pub struct Manifest {
    pub schema_version: SchemaVersion,
    pub station_id: String,
    pub name: CompactL10n,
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
    /// Schema 1.4 named buildings; empty before 1.4.
    pub buildings: Vec<Building>,
    /// Schema 1.4 magnetic declination at the anchor, degrees east of true
    /// north. `None` when absent, non-finite or beyond `±90°`; `-0.0` reads as `0.0`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub magnetic_declination_deg: Option<f32>,
    /// Chunking of the background streetscape; `None` before a `--ground` export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub context_ground: Option<ContextGround>,
}

#[derive(Deserialize)]
struct RawManifest {
    schema_version: String,
    station_id: String,
    name: Option<RawL10n>,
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
    #[serde(default)]
    buildings: Vec<RawBuilding>,
    #[serde(default, alias = "declination_deg")]
    magnetic_declination_deg: Option<f64>,
    #[serde(default)]
    context_ground: Option<ContextGround>,
}

#[derive(Deserialize)]
struct RawBuilding {
    building_id: String,
    name: Option<RawL10n>,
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
    building_id: Option<String>,
    z_m: f64,
    elevation_source: Option<String>,
    display_order: Option<i32>,
    #[serde(default)]
    external_codes: BTreeMap<String, Vec<String>>,
    glb_path: String,
    bbox_wgs84: Option<[f64; 4]>,
}

#[derive(Default)]
struct RawEntries {
    imdf_manifest: Option<String>,
    pmtiles_2d: Option<String>,
    tileset_3d: Option<String>,
    circulation_glb: Option<String>,
    circulation_spec: Option<String>,
    connector_views: Option<String>,
    circulation_fallback_glb: Option<String>,
    prop_instances: Option<String>,
    context_glb: Option<String>,
    context_ground_glb: Option<String>,
    context_plan_geojson: Option<String>,
    context_props: Option<String>,
    context_labels: Option<String>,
    network_graph: String,
    poi_index: String,
    icon_atlas: Option<String>,
}

/// Hand-written rather than `#[derive(Deserialize)]`, whose 16-field visitor
/// expands to ~16 KiB at `opt-level = 3`.
impl<'de> Deserialize<'de> for RawEntries {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = RawEntries;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an entries map")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<RawEntries, A::Error> {
                let mut out = RawEntries::default();
                let mut network_graph: Option<String> = None;
                let mut poi_index: Option<String> = None;
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match &*key {
                        "network_graph" => network_graph = Some(map.next_value()?),
                        "poi_index" => poi_index = Some(map.next_value()?),
                        key => {
                            let slot = match key {
                                "imdf_manifest" => Some(&mut out.imdf_manifest),
                                "pmtiles_2d" => Some(&mut out.pmtiles_2d),
                                "tileset_3d" => Some(&mut out.tileset_3d),
                                "circulation_glb" => Some(&mut out.circulation_glb),
                                "circulation_spec" => Some(&mut out.circulation_spec),
                                "connector_views" => Some(&mut out.connector_views),
                                "circulation_fallback_glb" => Some(&mut out.circulation_fallback_glb),
                                "prop_instances" => Some(&mut out.prop_instances),
                                "context_glb" => Some(&mut out.context_glb),
                                "context_ground_glb" => Some(&mut out.context_ground_glb),
                                "context_plan_geojson" => Some(&mut out.context_plan_geojson),
                                "context_props" => Some(&mut out.context_props),
                                "context_labels" => Some(&mut out.context_labels),
                                "icon_atlas" => Some(&mut out.icon_atlas),
                                _ => None,
                            };
                            match slot {
                                Some(slot) => *slot = map.next_value()?,
                                None => {
                                    map.next_value::<serde::de::IgnoredAny>()?;
                                }
                            }
                        }
                    }
                }
                out.network_graph = network_graph.ok_or_else(|| serde::de::Error::missing_field("network_graph"))?;
                out.poi_index = poi_index.ok_or_else(|| serde::de::Error::missing_field("poi_index"))?;
                Ok(out)
            }
        }
        deserializer.deserialize_map(V)
    }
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

/// A relative archive member path: not empty, not absolute, no backslash, no
/// drive prefix, and no empty, `.` or `..` segment.
pub(crate) fn is_safe_entry_path(path: &str) -> bool {
    !path.is_empty() && !path.contains(['\\', ':']) && path.split('/').all(|segment| !matches!(segment, "" | "." | ".."))
}

/// `manifest.context_ground`, checked: its GLB stays inside the archive and
/// a negative chunk size reads as unknown (`0`).
fn context_ground(ground: Option<ContextGround>) -> Result<Option<ContextGround>, PackageError> {
    let Some(mut ground) = ground else { return Ok(None) };
    if !is_safe_entry_path(&ground.glb) {
        return Err(PackageError::schema(MANIFEST_ENTRY, "context_ground.glb: must be a relative archive path"));
    }
    ground.chunk_size_m = ground.chunk_size_m.max(0.0);
    Ok(Some(ground))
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
        if raw.floors.len() > crate::package::levels::MAX_LEVELS {
            return Err(PackageError::TooManyLevels { limit: crate::package::levels::MAX_LEVELS });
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
                name: RawL10n::compact(f.name, &f.short_name),
                building_id: f.building_id.filter(|b| !b.is_empty()),
                level_id: f.level_id,
                ordinal: f.ordinal,
                short_name: f.short_name,
                z_m: f.z_m,
                elevation_source: ElevationSource::parse(f.elevation_source.as_deref()),
                display_order: f.display_order,
                external_codes: f.external_codes,
                glb_path: f.glb_path,
                bbox_wgs84: f.bbox_wgs84,
            });
        }
        // Primary key z_m; `display_order` (v1.1) breaks ties between floors
        // sharing an ordinal (M2F vs 2F). The trailing keys only pin a total order.
        crate::sort::shell_sort_by(&mut floors, |a, b| {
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
            ("connector_views", &raw.entries.connector_views),
            ("circulation_fallback_glb", &raw.entries.circulation_fallback_glb),
            ("prop_instances", &raw.entries.prop_instances),
        ] {
            if path.as_deref() == Some("") {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("entries.{field}: must not be empty")));
            }
        }
        for (field, path) in [
            ("context_ground_glb", &raw.entries.context_ground_glb),
            ("context_plan_geojson", &raw.entries.context_plan_geojson),
            ("context_props", &raw.entries.context_props),
            ("context_labels", &raw.entries.context_labels),
        ] {
            if path.as_deref().is_some_and(|p| !is_safe_entry_path(p)) {
                return Err(PackageError::schema(MANIFEST_ENTRY, format!("entries.{field}: must be a relative archive path")));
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
                name: p.name.map(|n| RawL10n::compact(Some(n), &p.id)),
                id: p.id,
                level_id: p.level_id,
                lon: p.lon,
                lat: p.lat,
                z_m: p.z_m,
                target_station_id: p.target_station_id,
            });
        }

        let buildings = raw
            .buildings
            .into_iter()
            .filter(|b| !b.building_id.is_empty())
            .map(|b| Building { name: RawL10n::compact(b.name, &b.building_id), building_id: b.building_id })
            .collect();
        Ok(Self {
            schema_version,
            name: RawL10n::compact(raw.name, &raw.station_id),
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
                connector_views: raw.entries.connector_views,
                circulation_fallback_glb: raw.entries.circulation_fallback_glb,
                prop_instances: raw.entries.prop_instances,
                context_glb: raw.entries.context_glb,
                context_ground_glb: raw.entries.context_ground_glb,
                context_plan_geojson: raw.entries.context_plan_geojson,
                context_props: raw.entries.context_props,
                context_labels: raw.entries.context_labels,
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
            buildings,
            magnetic_declination_deg: raw.magnetic_declination_deg.filter(|d| d.is_finite() && d.abs() <= 90.0).map(|d| d as f32 + 0.0),
            context_ground: context_ground(raw.context_ground)?,
        })
    }
}

impl Manifest {
    /// The building `building_id` names, if the manifest lists it.
    pub fn building(&self, building_id: &str) -> Option<&Building> {
        self.buildings.iter().find(|b| b.building_id == building_id)
    }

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
                &e.connector_views,
                &e.circulation_fallback_glb,
                &e.prop_instances,
                &e.context_glb,
                &e.context_ground_glb,
                &e.context_plan_geojson,
                &e.context_props,
                &e.context_labels,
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
        let pair = |ja: Option<&str>, en: Option<&str>| {
            let mut m = RawMap::default();
            m.slots[0] = ja.map(Into::into);
            m.slots[1] = en.map(Into::into);
            RawL10n::Map(Box::new(m))
        };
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

    #[test]
    fn l10n_v1_4_five_languages_and_provenance() {
        use super::super::l10n::Lang;
        let parse = |s: &str| RawL10n::compact(Some(serde_json::from_str::<RawL10n>(s).unwrap()), "x");
        let gate = parse(
            r#"{"ja":"中央改札","en":"Central Gate","zh-Hant":"中央剪票口","zh-Hans":"中央检票口","ko":"중앙 개찰구","ja-Hira":"ちゅうおうかいさつ","_machine":["ko","zh-Hans"]}"#,
        );
        assert_eq!(gate.get(Lang::ZhHant), "中央剪票口");
        assert_eq!(gate.get(Lang::ZhHans), "中央检票口");
        assert_eq!(gate.get(Lang::Ko), "중앙 개찰구");
        assert_eq!(gate.reading(), Some("ちゅうおうかいさつ"));
        assert!(gate.is_machine(Lang::Ko) && gate.is_machine(Lang::ZhHans) && !gate.is_machine(Lang::ZhHant) && !gate.is_machine(Lang::En));
        assert_eq!(gate.secondary_ja(Lang::Ko), Some("中央改札"));

        let fallback = parse(r#"{"ja":"Main Hall","en":"Main Hall","_fallback":["ja"]}"#);
        assert!(fallback.is_ja_fallback());
        assert_eq!(fallback.secondary_ja(Lang::En), None);
        let other_keys = parse(r#"{"ja":"中央改札","en":"Central Gate","_fallback":["en"]}"#);
        assert!(!other_keys.is_ja_fallback(), "a fallback list without ja keeps the sign");
        assert_eq!(other_keys.secondary_ja(Lang::Ko), Some("中央改札"));
        assert!(super::super::l10n::is_kanji_signage_ja(other_keys.ja()));
        assert_eq!(other_keys.get(Lang::ZhHant), "中央改札", "a Kanji sign still stands in for zh-Hant");
        assert!(parse(r#"{"ja":"Main Hall","_fallback":true}"#).is_ja_fallback());
        assert!(!parse(r#"{"ja":"北口","_fallback":[true]}"#).is_ja_fallback());
        let english_only = parse(r#"{"en":"Gate"}"#);
        assert_eq!((english_only.ja(), english_only.is_ja_fallback()), ("Gate", true));
        let legacy = parse(r#"{"ja":"北口","_machine":true}"#);
        assert!(
            !legacy.is_machine(Lang::Ja) && !legacy.is_machine(Lang::En) && legacy.ja() == "北口",
            "a missing translation falls back to the sign, which no machine wrote"
        );
        assert_eq!(parse(r#""東口""#).get(Lang::Ko), "東口");
    }
}

#[cfg(test)]
mod declination_tests {
    use super::*;

    fn manifest(extra: &str) -> Result<Manifest, PackageError> {
        let json = format!(
            r#"{{"schema_version":"1.0","station_id":"s","anchor":{{"lon":0.0,"lat":0.0,"elev_m":0.0}},
               "floors":[{{"level_id":"l","ordinal":0,"short_name":"1F","z_m":0.0,"glb_path":"f.glb"}}],
               "entries":{{"network_graph":"g.json","poi_index":"p.json"}}{extra}}}"#
        );
        Manifest::parse(json.as_bytes())
    }

    #[test]
    fn magnetic_declination_is_optional_guarded_and_sign_normalised() {
        assert_eq!(manifest("").unwrap().magnetic_declination_deg, None);
        for key in ["magnetic_declination_deg", "declination_deg"] {
            assert_eq!(manifest(&format!(r#","{key}":null"#)).unwrap().magnetic_declination_deg, None, "{key}");
            assert_eq!(manifest(&format!(r#","{key}":-7.5"#)).unwrap().magnetic_declination_deg, Some(-7.5), "{key}");
            assert_eq!(manifest(&format!(r#","{key}":90.0"#)).unwrap().magnetic_declination_deg, Some(90.0), "{key}");
            assert_eq!(manifest(&format!(r#","{key}":-90.0"#)).unwrap().magnetic_declination_deg, Some(-90.0), "{key}");
            assert_eq!(manifest(&format!(r#","{key}":90.5"#)).unwrap().magnetic_declination_deg, None, "{key}");
            assert_eq!(manifest(&format!(r#","{key}":-90.5"#)).unwrap().magnetic_declination_deg, None, "{key}");
            assert_eq!(manifest(&format!(r#","{key}":-1e9"#)).unwrap().magnetic_declination_deg, None, "{key}");
            let zero = manifest(&format!(r#","{key}":-0.0"#)).unwrap().magnetic_declination_deg.unwrap();
            assert!(zero == 0.0 && zero.is_sign_positive(), "{key}");
        }
    }
}

#[cfg(test)]
mod background_map_tests {
    use super::*;

    fn manifest(entries: &str, extra: &str) -> Result<Manifest, PackageError> {
        let json = format!(
            r#"{{"schema_version":"1.0","station_id":"s","anchor":{{"lon":0.0,"lat":0.0,"elev_m":0.0}},
               "floors":[{{"level_id":"l","ordinal":0,"short_name":"1F","z_m":0.0,"glb_path":"f.glb"}}],
               "entries":{{"network_graph":"g.json","poi_index":"p.json"{entries}}}{extra}}}"#
        );
        Manifest::parse(json.as_bytes())
    }

    #[test]
    fn older_bundles_parse_without_background_maps() {
        let m = manifest("", "").unwrap();
        assert_eq!((m.entries.context_ground_glb, m.entries.context_plan_geojson, m.entries.context_props, m.context_ground), (None, None, None, None));
    }

    #[test]
    fn ground_entries_and_chunks_parse() {
        let m = manifest(
            r#","context_ground_glb":"3d/context_ground.glb","context_plan_geojson":"context/plan.geojson","context_props":"context/props.json""#,
            r#","context_ground":{"glb":"3d/context_ground.glb","chunk_size_m":100,"chunks":[
                {"node":"ground_0_0","min":[-100,-1,-100],"max":[0,2,0]}]}"#,
        )
        .unwrap();
        assert_eq!(m.entries.context_ground_glb.as_deref(), Some("3d/context_ground.glb"));
        assert_eq!(m.entries.context_plan_geojson.as_deref(), Some("context/plan.geojson"));
        assert_eq!(m.entries.context_props.as_deref(), Some("context/props.json"));
        let ground = m.context_ground.clone().expect("context_ground");
        assert!(ground.slab_mask_excluded, "defaults to excluded");
        assert_eq!(ground.chunk_size_m, 100.0);
        assert_eq!(ground.chunks, vec![GroundChunk { node: "ground_0_0".into(), min: [-100.0, -1.0, -100.0], max: [0.0, 2.0, 0.0] }]);
        let refs = m.referenced_paths();
        assert!(refs.contains(&"3d/context_ground.glb") && refs.contains(&"context/plan.geojson") && refs.contains(&"context/props.json"));
    }

    #[test]
    fn a_ground_block_is_typed_and_its_glb_stays_in_the_archive() {
        assert_eq!(manifest("", r#","context_ground":null"#).unwrap().context_ground, None);
        for extra in [
            r#","context_ground":{"chunks":[]}"#,
            r#","context_ground":7"#,
            r#","context_ground":{"glb":"g.glb","chunks":[{"node":"a","min":[0,0],"max":[1,1,1]}]}"#,
        ] {
            assert!(matches!(manifest("", extra), Err(PackageError::Schema { .. })), "{extra}");
        }
        assert!(matches!(manifest("", r#","context_ground":{"glb":"../x.glb"}"#), Err(PackageError::Schema { .. })));
        let explicit = manifest("", r#","context_ground":{"glb":"3d/g.glb","slab_mask_excluded":false,"chunk_size_m":-5}"#).unwrap().context_ground.unwrap();
        assert!(!explicit.slab_mask_excluded);
        assert_eq!(explicit.chunk_size_m, 0.0);
    }

    #[test]
    fn background_entry_paths_must_stay_inside_the_archive() {
        for bad in ["", "/etc/g.glb", "../g.glb", "3d/../../g.glb", "3d//g.glb", "./g.glb", "c:/g.glb", "3d\\g.glb"] {
            for key in ["context_ground_glb", "context_plan_geojson", "context_props"] {
                let entries = format!(r#","{key}":{}"#, serde_json::to_string(bad).unwrap());
                assert!(matches!(manifest(&entries, ""), Err(PackageError::Schema { .. })), "{key} = {bad:?}");
            }
        }
        assert!(is_safe_entry_path("context/plan.geojson") && is_safe_entry_path("3d/context_ground.glb"));
    }
}

#[cfg(test)]
mod elevation_source_tests {
    use super::*;
    use crate::package::levels::Levels;

    #[test]
    fn manifest_and_levels_parse_elevation_source_cleanly() {
        let json = r#"{
            "schema_version": "1.1",
            "station_id": "synth-elev",
            "content_hash": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
            "anchor": { "lon": 0.0, "lat": 0.0, "elev_m": 0.0 },
            "floors": [
                { "level_id": "b2f", "ordinal": -2, "short_name": "B2F", "z_m": -10.0, "elevation_source": "Estimated", "glb_path": "3d/b2f.glb" },
                { "level_id": "b1f", "ordinal": -1, "short_name": "B1F", "z_m": -5.0, "elevation_source": "SURVEYED", "glb_path": "3d/b1f.glb" },
                { "level_id": "1f",  "ordinal":  0, "short_name": "1F",  "z_m": 0.0,  "glb_path": "3d/1f.glb" },
                { "level_id": "2f",  "ordinal":  1, "short_name": "2F",  "z_m": 5.0,  "elevation_source": "measured", "glb_path": "3d/2f.glb" },
                { "level_id": "3f",  "ordinal":  2, "short_name": "3F",  "z_m": 10.0, "elevation_source": "blueprint", "glb_path": "3d/3f.glb" },
                { "level_id": "4f",  "ordinal":  3, "short_name": "4F",  "z_m": 15.0, "elevation_source": "other_future", "glb_path": "3d/4f.glb" },
                { "level_id": "5f",  "ordinal":  4, "short_name": "5F",  "z_m": 20.0, "elevation_source": "Source_Network", "glb_path": "3d/5f.glb" }
            ],
            "entries": { "network_graph": "g.json", "poi_index": "p.json" }
        }"#;
        let m = Manifest::parse(json.as_bytes()).unwrap();
        let levels = Levels::from_floors(&m.floors).unwrap();

        let check = |id: &str, expected: ElevationSource, is_est: bool| {
            let idx = levels.index_of(id).expect(id);
            let lvl = levels.get(idx);
            assert_eq!(lvl.elevation_source, expected, "{id}");
            assert_eq!(lvl.elevation_is_estimated(), is_est, "{id}");
        };
        check("b2f", ElevationSource::Estimated, true);
        check("b1f", ElevationSource::Surveyed, false);
        check("1f", ElevationSource::Unknown, false);
        check("2f", ElevationSource::Surveyed, false);
        check("3f", ElevationSource::Surveyed, false);
        check("4f", ElevationSource::Unknown, false);
        check("5f", ElevationSource::SourceNetwork, false);

        // Omitted elevation_source stays omitted in serialized output (zero churn for v1.0/v1.1).
        let f1_json = serde_json::to_value(levels.get(levels.index_of("1f").unwrap())).unwrap();
        assert!(f1_json.get("elevation_source").is_none());
        let b2_json = serde_json::to_value(levels.get(levels.index_of("b2f").unwrap())).unwrap();
        assert_eq!(b2_json.get("elevation_source").and_then(|v| v.as_str()), Some("estimated"));
    }
}
