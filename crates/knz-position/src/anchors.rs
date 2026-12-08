//! Tier 0 sign anchors: QR codes and NFC tags on station signage.
//!
//! A scanned payload names a place in one of several ways. Resolution tries,
//! in order:
//!
//! 1. an entry of the host-supplied [`AnchorRegistry`] by `anchor_id` (or an
//!    `external_code` the registry lists);
//! 2. an explicit scheme: `node:<id>`, `unit:<unit_id>`, `poi:<poi_id>`,
//!    `ext:<namespace>:<code>`, `anchor:<id>`;
//! 3. a bare string as a node id, a `unit_id`, then a POI id.
//!
//! Signs printed as links carry the same names as a URI, under the
//! `knznav://` or `stanavi://` scheme:
//!
//! ```text
//! knznav://anchor?anchor=<anchor_id>          → anchor:<anchor_id>
//! knznav://anchor?node=<id>                   → node:<id>
//! knznav://anchor?unit=<unit_id>              → unit:<unit_id>
//! knznav://anchor?poi=<poi_id>                → poi:<poi_id>
//! knznav://anchor?code=<namespace:code>       → ext:<namespace>:<code>
//! knznav://anchor?code=<code>&ns=<namespace>  → ext:<namespace>:<code>
//! ```
//!
//! Values are percent-decoded; exactly one of `anchor`, `node`, `unit`,
//! `poi` and `code` is required. An optional `h=<degrees>` gives the way a
//! reader faces the sign. Other fields are ignored, so signs printed later
//! may carry more without breaking this reader.
//!
//! An `ext:` code that only names a storey (`floors[].external_codes`)
//! locks the floor without moving the traveller along it.

use knz_core::package::levels::LevelIdx;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::NodeIdx;
use knz_core::routing::spatial::LevelScope;
use serde::{Deserialize, Serialize, Serializer};

use crate::radio::to_xy;
use crate::types::PositionError;

/// Snap radius for an anchor given by coordinates.
const ANCHOR_SNAP_M: f32 = 15.0;

/// One surveyed sign.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AnchorSpec {
    pub anchor_id: String,
    #[serde(default)]
    pub node_id: Option<u32>,
    #[serde(default)]
    pub unit_id: Option<String>,
    #[serde(default)]
    pub poi_id: Option<String>,
    /// Operator codes printed on the sign, `namespace:code`.
    #[serde(default)]
    pub external_codes: Vec<String>,
    #[serde(default)]
    pub level_id: Option<String>,
    #[serde(default)]
    pub lon: Option<f64>,
    #[serde(default)]
    pub lat: Option<f64>,
    /// Which way a reader faces the sign, degrees clockwise from north.
    #[serde(default)]
    pub facing_deg: Option<f32>,
}

#[derive(Debug, Clone, Default)]
pub struct AnchorRegistry {
    anchors: Vec<AnchorSpec>,
}

impl AnchorRegistry {
    pub fn new(mut anchors: Vec<AnchorSpec>) -> Self {
        for &gap in &[701usize, 301, 132, 57, 23, 10, 4, 1] {
            for i in gap..anchors.len() {
                let mut j = i;
                while j >= gap && anchors[j].anchor_id < anchors[j - gap].anchor_id {
                    anchors.swap(j, j - gap);
                    j -= gap;
                }
            }
        }
        Self { anchors }
    }

    /// `[{anchor_id, node_id?, unit_id?, poi_id?, external_codes?, level_id?, lon?, lat?, facing_deg?}, …]`
    pub fn from_json(json: &[u8]) -> Result<Self, PositionError> {
        let anchors: Vec<AnchorSpec> = serde_json::from_slice(json).map_err(|e| PositionError::InvalidInput(format!("anchors: {e}")))?;
        Ok(Self::new(anchors))
    }

    pub fn len(&self) -> usize {
        self.anchors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.anchors.is_empty()
    }

    fn by_id(&self, id: &str) -> Option<&AnchorSpec> {
        self.anchors.binary_search_by(|a| a.anchor_id.as_str().cmp(id)).ok().map(|i| &self.anchors[i])
    }

    fn by_id_ci(&self, id: &str) -> Option<&AnchorSpec> {
        let needle = id.trim();
        if needle.is_empty() {
            return None;
        }
        self.anchors.iter().find(|a| a.anchor_id.trim().eq_ignore_ascii_case(needle))
    }

    fn by_external_code(&self, code: &str) -> Option<&AnchorSpec> {
        self.anchors.iter().find(|a| a.external_codes.iter().any(|c| c == code))
    }

    fn by_external_code_ci(&self, code: &str) -> Option<&AnchorSpec> {
        let needle = code.trim();
        if needle.is_empty() {
            return None;
        }
        self.anchors.iter().find(|a| {
            a.external_codes.iter().any(|c| {
                let trimmed = c.trim();
                trimmed.eq_ignore_ascii_case(needle)
                    || (!needle.contains(':') && trimmed.split_once(':').is_some_and(|(_, suffix)| suffix.trim().eq_ignore_ascii_case(needle)))
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorMatch {
    Registry,
    Node,
    Unit,
    Poi,
    /// Only a storey: the floor is locked, the position is kept.
    FloorCode,
}

impl Serialize for AnchorMatch {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(match self {
            Self::Registry => "registry",
            Self::Node => "node",
            Self::Unit => "unit",
            Self::Poi => "poi",
            Self::FloorCode => "floor_code",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ResolvedAnchor {
    pub anchor_id: Option<String>,
    pub matched: AnchorMatch,
    /// `None` for a floor-only code.
    #[serde(skip)]
    pub node: Option<NodeIdx>,
    pub node_id: Option<u32>,
    #[serde(skip)]
    pub level: LevelIdx,
    pub level_id: String,
    pub facing_deg: Option<f32>,
    /// Optional destination POI id carried by an anchor URL (`?to=<poi_id>`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

fn node_by_unit(pkg: &LoadedPackage, unit: &str) -> Option<NodeIdx> {
    let graph = pkg.graph();
    (0..graph.node_count() as NodeIdx)
        .find(|&n| graph.node_unit_id(n) == Some(unit))
        .or_else(|| pkg.pois().all().iter().find(|p| p.unit_id.as_deref() == Some(unit)).map(|p| p.node))
        .or_else(|| graph.edges().iter().find(|e| e.unit_id.as_deref() == Some(unit)).map(|e| e.from))
}

fn node_by_poi(pkg: &LoadedPackage, id: &str) -> Option<NodeIdx> {
    pkg.pois().index_of(id).map(|p| pkg.pois().get(p).node)
}

/// Case-insensitive trimmed match against `Poi::signage_code` (and `Poi::asset_id` fallback).
///
/// When a code matches POIs on multiple distinct floors/levels, prefers a unique match on
/// `current_level` if provided; otherwise returns [`PositionError::AmbiguousAnchor`] instead of
/// silently locking the first floor.
fn node_by_sign_code(pkg: &LoadedPackage, code: &str, current_level: Option<LevelIdx>) -> Result<Option<NodeIdx>, PositionError> {
    let needle = code.trim();
    if needle.is_empty() {
        return Ok(None);
    }
    let graph = pkg.graph();
    let pick_from = |matches: Vec<NodeIdx>| -> Result<Option<NodeIdx>, PositionError> {
        if matches.is_empty() {
            return Ok(None);
        }
        let first_level = graph.node_level(matches[0]);
        let multi_floor = matches.iter().any(|&n| graph.node_level(n) != first_level);
        if !multi_floor {
            return Ok(Some(matches[0]));
        }
        if let Some(cur) = current_level {
            let mut unique: Option<NodeIdx> = None;
            let mut ambiguous = false;
            for &n in &matches {
                if graph.node_level(n) == cur {
                    match unique {
                        None => unique = Some(n),
                        Some(first) if first == n => {}
                        Some(_) => {
                            ambiguous = true;
                            break;
                        }
                    }
                }
            }
            if !ambiguous {
                if let Some(n) = unique {
                    return Ok(Some(n));
                }
            }
        }
        Err(PositionError::AmbiguousAnchor(needle.to_owned()))
    };

    let by_signage: Vec<NodeIdx> =
        pkg.pois().all().iter().filter(|p| p.signage_code.as_deref().is_some_and(|c| c.trim().eq_ignore_ascii_case(needle))).map(|p| p.node).collect();
    if !by_signage.is_empty() {
        return pick_from(by_signage);
    }

    let by_asset: Vec<NodeIdx> =
        pkg.pois().all().iter().filter(|p| p.asset_id.as_deref().is_some_and(|a| a.trim().eq_ignore_ascii_case(needle))).map(|p| p.node).collect();
    pick_from(by_asset)
}

fn floor_code(pkg: &LoadedPackage, code: &str) -> Option<LevelIdx> {
    let (namespace, code) = code.split_once(':')?;
    pkg.levels().by_external_code(namespace, code)
}

fn resolve_spec(pkg: &LoadedPackage, spec: &AnchorSpec) -> Result<ResolvedAnchor, PositionError> {
    let graph = pkg.graph();
    let unknown = || PositionError::UnknownAnchor(spec.anchor_id.clone());
    let node = if let Some(id) = spec.node_id {
        Some(graph.node_index(id).ok_or(PositionError::UnknownNode(id))?)
    } else if let Some(unit) = &spec.unit_id {
        Some(node_by_unit(pkg, unit).ok_or_else(unknown)?)
    } else if let Some(poi) = &spec.poi_id {
        Some(node_by_poi(pkg, poi).ok_or_else(|| PositionError::UnknownPoi(poi.clone()))?)
    } else if let (Some(lon), Some(lat), Some(level_id)) = (spec.lon, spec.lat, &spec.level_id) {
        if !lon.is_finite() || !lat.is_finite() {
            return Err(PositionError::InvalidInput(format!("anchor {:?} has a non-finite position", spec.anchor_id)));
        }
        let level = pkg.levels().index_of(level_id).ok_or_else(|| PositionError::UnknownLevel(level_id.clone()))?;
        let [x, y] = to_xy(pkg, lon, lat);
        Some(
            pkg.snap_xy(x, y, level, LevelScope::Exact, ANCHOR_SNAP_M)
                .or_else(|| pkg.snap_xy(x, y, level, LevelScope::Floor, ANCHOR_SNAP_M))
                .ok_or(PositionError::NoNodeNearby)?
                .node,
        )
    } else {
        None
    };
    let (node, level, matched) = match node {
        Some(node) => (Some(node), graph.node_level(node), AnchorMatch::Registry),
        None => {
            let level = spec
                .level_id
                .as_deref()
                .and_then(|id| pkg.levels().index_of(id))
                .or_else(|| spec.external_codes.iter().find_map(|c| floor_code(pkg, c)))
                .ok_or_else(unknown)?;
            (None, level, AnchorMatch::FloorCode)
        }
    };
    Ok(ResolvedAnchor {
        anchor_id: Some(spec.anchor_id.clone()),
        matched,
        node,
        node_id: node.map(|n| graph.node_id(n)),
        level,
        level_id: pkg.levels().get(level).level_id.clone(),
        facing_deg: spec.facing_deg.filter(|f| f.is_finite()).map(|f| f.rem_euclid(360.0)),
        to: None,
    })
}

fn at_node(pkg: &LoadedPackage, node: NodeIdx, matched: AnchorMatch) -> ResolvedAnchor {
    let graph = pkg.graph();
    let level = graph.node_level(node);
    ResolvedAnchor {
        anchor_id: None,
        matched,
        node: Some(node),
        node_id: Some(graph.node_id(node)),
        level,
        level_id: pkg.levels().get(level).level_id.clone(),
        facing_deg: None,
        to: None,
    }
}

const URI_PREFIXES: [&str; 2] = ["knznav://anchor?", "stanavi://anchor?"];

/// Parsed fields of a sign URI (`https://`, `knznav://anchor?`, `stanavi://anchor?`).
#[derive(Debug, Clone, PartialEq)]
struct ParsedUri {
    canonical: String,
    facing: Option<f32>,
    to: Option<String>,
}

fn percent_decode(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                // `from_str_radix` takes a leading sign: "%+a" would decode as 0x0a.
                let hex = bytes.get(i + 1..i + 3).filter(|h| h.iter().all(u8::is_ascii_hexdigit))?;
                out.push(u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// Extracts the query string from an anchor URI (`knznav://anchor?`, `stanavi://anchor?`, or
/// `https://<host><path>?<query>`). Returns `None` for non-URI payloads or unrelated custom routes,
/// and `Some(Err(..))` for unsupported schemes (e.g. `http://`) or malformed `https://` URLs.
fn extract_uri_query<'a>(payload: &'a str, invalid: &impl Fn(&str) -> PositionError) -> Option<Result<&'a str, PositionError>> {
    if let Some(prefix) = URI_PREFIXES.iter().find(|p| payload.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p))) {
        let query = payload[prefix.len()..].split('#').next().unwrap_or("");
        return Some(Ok(query));
    }
    let (scheme, after_scheme) = payload.split_once("://")?;
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
        return None;
    }
    if scheme.eq_ignore_ascii_case("knznav") || scheme.eq_ignore_ascii_case("stanavi") {
        // Non-anchor custom routes (e.g. `knznav://route?...`) are not anchor URIs.
        return None;
    }
    if !scheme.eq_ignore_ascii_case("https") {
        return Some(Err(invalid("only https://, knznav:// and stanavi:// anchor URIs are supported")));
    }
    if payload.bytes().any(|b| b.is_ascii_whitespace() || b.is_ascii_control()) {
        return Some(Err(invalid("URL contains whitespace or control characters")));
    }
    let (authority_and_path, raw_query) = match after_scheme.split_once('?') {
        Some(parts) => parts,
        None => return Some(Err(invalid("missing query string"))),
    };
    let host = authority_and_path.split('/').next().unwrap_or("");
    if host.is_empty() || host.contains('@') || host.starts_with('.') || host.ends_with('.') {
        return Some(Err(invalid("missing or invalid host")));
    }
    let query = raw_query.split('#').next().unwrap_or("");
    Some(Ok(query))
}

/// A sign URI as the prefix form it stands for, optional facing bearing, and optional `to` POI id.
/// `None` when `payload` is not an anchor URI at all.
fn parse_uri(payload: &str) -> Option<Result<ParsedUri, PositionError>> {
    let invalid = |reason: &str| PositionError::InvalidInput(format!("anchor URI {payload:?}: {reason}"));
    let query = match extract_uri_query(payload, &invalid)? {
        Ok(q) => q,
        Err(err) => return Some(Err(err)),
    };
    let parse = || {
        let mut fields: Vec<(&str, String)> = Vec::new();
        for pair in query.split('&').filter(|pair| !pair.is_empty()) {
            let (key, value) = pair.split_once('=').ok_or_else(|| invalid("a field has no value"))?;
            let value = percent_decode(value).filter(|v| !v.is_empty()).ok_or_else(|| invalid("a value is empty or badly escaped"))?;
            if fields.iter().any(|(k, _)| *k == key) {
                return Err(invalid("a field is repeated"));
            }
            fields.push((key, value));
        }
        let field = |key: &str| fields.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str());
        let facing = match field("h") {
            None => None,
            Some(h) => Some(h.parse::<f32>().ok().filter(|h| h.is_finite()).ok_or_else(|| invalid("h is not a bearing"))?.rem_euclid(360.0)),
        };
        let to = field("to").map(|v| v.trim().to_owned()).filter(|v| !v.is_empty());
        let targets: Vec<String> = ["anchor", "node", "unit", "poi", "code"]
            .into_iter()
            .filter_map(|key| {
                let value = field(key)?;
                Some(match (key, field("ns")) {
                    ("code", Some(ns)) => format!("ext:{ns}:{value}"),
                    ("code", None) => format!("ext:{value}"),
                    _ => format!("{key}:{value}"),
                })
            })
            .collect();
        match <[String; 1]>::try_from(targets) {
            Ok([canonical]) => Ok(ParsedUri { canonical, facing, to }),
            Err(_) => Err(invalid("give exactly one of anchor, node, unit, poi and code")),
        }
    };
    Some(parse())
}

/// Resolves a scanned QR / NFC payload or typed sign code.
pub fn resolve(pkg: &LoadedPackage, registry: &AnchorRegistry, payload: &str) -> Result<ResolvedAnchor, PositionError> {
    resolve_with_context(pkg, registry, payload, None)
}

/// Resolves a scanned QR / NFC payload or typed sign code, using `current_level` (when known)
/// to disambiguate codes shared across multiple storeys (such as an elevator `asset_id`).
pub fn resolve_with_context(
    pkg: &LoadedPackage,
    registry: &AnchorRegistry,
    payload: &str,
    current_level: Option<LevelIdx>,
) -> Result<ResolvedAnchor, PositionError> {
    let payload = payload.trim();
    if payload.is_empty() {
        return Err(PositionError::UnknownAnchor(String::new()));
    }
    if let Some(uri) = parse_uri(payload) {
        let ParsedUri { canonical, facing, to } = uri?;
        let mut resolved = resolve_with_context(pkg, registry, &canonical, current_level)?;
        resolved.facing_deg = facing.or(resolved.facing_deg);
        resolved.to = to;
        return Ok(resolved);
    }
    let unknown = || PositionError::UnknownAnchor(payload.to_owned());
    if let Some(spec) = registry.by_id(payload) {
        return resolve_spec(pkg, spec);
    }
    let graph = pkg.graph();
    if let Some((scheme, rest)) = payload.split_once(':') {
        match scheme {
            "anchor" => return registry.by_id(rest).or_else(|| registry.by_id_ci(rest)).ok_or_else(unknown).and_then(|spec| resolve_spec(pkg, spec)),
            "node" => {
                let id: u32 = rest.parse().map_err(|_| unknown())?;
                return graph.node_index(id).map(|n| at_node(pkg, n, AnchorMatch::Node)).ok_or(PositionError::UnknownNode(id));
            }
            "unit" => return node_by_unit(pkg, rest).map(|n| at_node(pkg, n, AnchorMatch::Unit)).ok_or_else(unknown),
            "poi" => return node_by_poi(pkg, rest).map(|n| at_node(pkg, n, AnchorMatch::Poi)).ok_or_else(|| PositionError::UnknownPoi(rest.to_owned())),
            "code" => {
                let rest = rest.trim();
                if let Some(spec) = registry.by_id_ci(rest).or_else(|| registry.by_external_code_ci(rest)) {
                    return resolve_spec(pkg, spec);
                }
                if let Some(node) = node_by_sign_code(pkg, rest, current_level)? {
                    return Ok(at_node(pkg, node, AnchorMatch::Poi));
                }
                return Err(unknown());
            }
            "ext" => {
                if let Some(spec) = registry.by_external_code(rest).or_else(|| registry.by_external_code_ci(rest)) {
                    return resolve_spec(pkg, spec);
                }
                if let Some(level) = floor_code(pkg, rest) {
                    return Ok(ResolvedAnchor {
                        anchor_id: None,
                        matched: AnchorMatch::FloorCode,
                        node: None,
                        node_id: None,
                        level,
                        level_id: pkg.levels().get(level).level_id.clone(),
                        facing_deg: None,
                        to: None,
                    });
                }
                // Bare sign codes passed via `?code=A3` / `?code=EV-2` without a namespace.
                if !rest.contains(':') {
                    if let Some(spec) = registry.by_id_ci(rest) {
                        return resolve_spec(pkg, spec);
                    }
                    if let Some(node) = node_by_sign_code(pkg, rest, current_level)? {
                        return Ok(at_node(pkg, node, AnchorMatch::Poi));
                    }
                }
                return Err(unknown());
            }
            _ => {}
        }
    }
    // Check sign codes and registry before raw numeric node ids so typing a numeric sign code (e.g. "5")
    // resolves to the sign-code POI rather than an arbitrary graph node 5.
    if let Some(spec) = registry.by_id_ci(payload).or_else(|| registry.by_external_code_ci(payload)) {
        return resolve_spec(pkg, spec);
    }
    if let Some(node) = node_by_sign_code(pkg, payload, current_level)? {
        return Ok(at_node(pkg, node, AnchorMatch::Poi));
    }
    if let Some(node) = payload.parse::<u32>().ok().and_then(|id| graph.node_index(id)) {
        return Ok(at_node(pkg, node, AnchorMatch::Node));
    }
    if let Some(node) = node_by_unit(pkg, payload) {
        return Ok(at_node(pkg, node, AnchorMatch::Unit));
    }
    if let Some(node) = node_by_poi(pkg, payload) {
        return Ok(at_node(pkg, node, AnchorMatch::Poi));
    }
    Err(unknown())
}

#[cfg(test)]
mod tests {
    use super::*;
    use knz_core::package::{LoadedPackage, OpenOptions};
    use knz_core::testkit::{demo_station, DemoOptions, GraphAuthor, LEVEL_1F};
    use serde_json::json;

    fn canonical(payload: &str) -> Result<ParsedUri, PositionError> {
        parse_uri(payload).expect("an anchor URI")
    }

    #[test]
    fn anchor_uris_map_onto_the_prefix_forms() {
        assert_eq!(canonical("knznav://anchor?anchor=QR-0001").unwrap(), ParsedUri { canonical: "anchor:QR-0001".into(), facing: None, to: None });
        assert_eq!(canonical("knznav://anchor?node=210&h=450").unwrap(), ParsedUri { canonical: "node:210".into(), facing: Some(90.0), to: None });
        assert_eq!(canonical("knznav://anchor?unit=unit-ev%20b").unwrap(), ParsedUri { canonical: "unit:unit-ev b".into(), facing: None, to: None });
        assert_eq!(canonical("KNZNAV://anchor?poi=poi-info").unwrap(), ParsedUri { canonical: "poi:poi-info".into(), facing: None, to: None });
        assert_eq!(canonical("knznav://anchor?code=signage%3AINFO-1").unwrap(), ParsedUri { canonical: "ext:signage:INFO-1".into(), facing: None, to: None });
        assert_eq!(canonical("knznav://anchor?code=2F&ns=signage&v=3").unwrap(), ParsedUri { canonical: "ext:signage:2F".into(), facing: None, to: None });
        assert_eq!(canonical("stanavi://anchor?node=7").unwrap(), ParsedUri { canonical: "node:7".into(), facing: None, to: None });
    }

    #[test]
    fn https_universal_anchor_urls_parse_target_heading_and_destination() {
        assert_eq!(
            canonical("https://nav.example.invalid/s/demo/anchor?anchor=QR-0001&h=135&to=poi-cafe").unwrap(),
            ParsedUri { canonical: "anchor:QR-0001".into(), facing: Some(135.0), to: Some("poi-cafe".into()) }
        );
        assert_eq!(
            canonical("HTTPS://nav.example.invalid/?code=A3&h=-90&to=poi%2Dgate%201#frag").unwrap(),
            ParsedUri { canonical: "ext:A3".into(), facing: Some(270.0), to: Some("poi-gate 1".into()) }
        );
        assert_eq!(
            canonical("https://nav.example.invalid/app?bundle=demo&poi=poi-info&to=poi-exit").unwrap(),
            ParsedUri { canonical: "poi:poi-info".into(), facing: None, to: Some("poi-exit".into()) }
        );
        assert_eq!(
            canonical("https://nav.example.invalid/anchor?code=B1-N4&ns=signage").unwrap(),
            ParsedUri { canonical: "ext:signage:B1-N4".into(), facing: None, to: None }
        );
    }

    #[test]
    fn malformed_anchor_uris_are_refused() {
        for bad in [
            "knznav://anchor?",
            "knznav://anchor?node",
            "knznav://anchor?node=",
            "knznav://anchor?node=1&unit=u",
            "knznav://anchor?node=1&node=2",
            "knznav://anchor?anchor=%zz",
            "knznav://anchor?anchor=%+a",
            "knznav://anchor?anchor=%-1",
            "knznav://anchor?anchor=%a",
            "knznav://anchor?node=1&h=north",
            "http://nav.example.invalid/anchor?anchor=QR-0001",
            "ftp://nav.example.invalid/anchor?anchor=QR-0001",
            "file:///tmp/anchor?anchor=QR-0001",
            "javascript://nav.example.invalid/?anchor=QR-0001",
            "https://nav.example.invalid/anchor",
            "https://?anchor=QR-0001",
            "https://user@nav.example.invalid/anchor?anchor=QR-0001",
            "https://nav.example.invalid/anchor?anchor=QR-0001&to=%zz",
            "https://nav.example.invalid/anchor?anchor=QR-0001&to=",
            "https://nav.example.invalid/anchor?anchor=QR-0001&code=A3",
            "https://nav.example.invalid/anchor?code=A3&h=NaN",
        ] {
            assert_eq!(canonical(bad).unwrap_err().code(), "invalid_request", "{bad}");
        }
        for not_a_uri in ["node:1", "knznav://route?node=1", "QR-0001", "A3", "EV-2"] {
            assert!(parse_uri(not_a_uri).is_none(), "{not_a_uri}");
        }
    }

    #[test]
    fn bare_sign_codes_and_https_urls_resolve_case_insensitively() {
        let mut g = GraphAuthor::new();
        g.node(10, 0.0, 0.0, LEVEL_1F, "walk");
        g.node(11, 10.0, 0.0, LEVEL_1F, "walk");
        g.node(12, 20.0, 0.0, LEVEL_1F, "walk");
        g.edge(10, 11, json!({}));
        g.edge(11, 12, json!({}));

        let mut exit_a3 = g.poi("poi-exit-a3", json!({ "ja": "A3出口", "en": "Exit A3" }), "exit", LEVEL_1F, (0.0, 0.0), 10);
        exit_a3["signage_code"] = json!("A3");
        let mut ev2 = g.poi("poi-ev-2", json!({ "ja": "エレベーター2", "en": "Elevator 2" }), "elevator", LEVEL_1F, (10.0, 0.0), 11);
        ev2["asset_id"] = json!("EV-2");

        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.graph = g.graph("1.1");
        fixture.pois = json!({ "pois": [exit_a3, ev2] });
        fixture.manifest.as_object_mut().unwrap().remove("portals");
        let pkg = LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).unwrap();

        let registry = AnchorRegistry::new(vec![AnchorSpec {
            anchor_id: "B1-N4".into(),
            node_id: Some(12),
            external_codes: vec!["signage:C9".into()],
            facing_deg: Some(45.0),
            ..AnchorSpec::default()
        }]);

        // Bare sign codes (case-insensitive + trimmed)
        let r_a3 = resolve(&pkg, &registry, "  a3 ").unwrap();
        assert_eq!((r_a3.matched, r_a3.node_id), (AnchorMatch::Poi, Some(10)));

        let r_ev2 = resolve(&pkg, &registry, "ev-2").unwrap();
        assert_eq!((r_ev2.matched, r_ev2.node_id), (AnchorMatch::Poi, Some(11)));

        let r_reg = resolve(&pkg, &registry, "b1-n4").unwrap();
        assert_eq!((r_reg.matched, r_reg.node_id, r_reg.facing_deg), (AnchorMatch::Registry, Some(12), Some(45.0)));

        let r_ext = resolve(&pkg, &registry, "c9").unwrap();
        assert_eq!((r_ext.matched, r_ext.node_id), (AnchorMatch::Registry, Some(12)));

        // HTTPS universal URL with sign code + heading + destination
        let r_https = resolve(&pkg, &registry, "https://nav.example.invalid/anchor?code=a3&h=200&to=poi-ev-2").unwrap();
        assert_eq!(r_https.node_id, Some(10));
        assert_eq!(r_https.facing_deg, Some(200.0));
        assert_eq!(r_https.to.as_deref(), Some("poi-ev-2"));

        // Unknown sign code & empty input
        assert_eq!(resolve(&pkg, &registry, "NO-SUCH-CODE").unwrap_err().code(), "unknown_anchor");
        assert_eq!(resolve(&pkg, &registry, "   ").unwrap_err().code(), "unknown_anchor");
    }

    #[test]
    fn numeric_sign_code_beats_node_id_and_multi_floor_asset_disambiguates_or_refuses() {
        use knz_core::testkit::LEVEL_B1;

        let mut g = GraphAuthor::new();
        // Node 5 is an unrelated corridor node; node 50 is the actual Platform 5 POI with signage_code "5".
        g.node(5, 0.0, 0.0, LEVEL_1F, "walk");
        g.node(50, 20.0, 0.0, LEVEL_1F, "walk");
        g.node(60, 10.0, 5.0, LEVEL_1F, "walk");
        g.node(61, 10.0, 5.0, LEVEL_B1, "walk");
        g.edge(5, 50, json!({}));
        g.edge(5, 60, json!({}));
        g.edge(60, 61, json!({ "connector": "elevator", "asset_id": "EV-2" }));

        let mut plat5 = g.poi("poi-plat-5", json!({ "ja": "5番線", "en": "Platform 5" }), "platform", LEVEL_1F, (20.0, 0.0), 50);
        plat5["signage_code"] = json!("5");
        let mut ev2_1f = g.poi("poi-ev2-1f", json!({ "ja": "EV-2 (1F)", "en": "EV-2 (1F)" }), "elevator", LEVEL_1F, (10.0, 5.0), 60);
        ev2_1f["asset_id"] = json!("EV-2");
        let mut ev2_b1 = g.poi("poi-ev2-b1", json!({ "ja": "EV-2 (B1F)", "en": "EV-2 (B1F)" }), "elevator", LEVEL_B1, (10.0, 5.0), 61);
        ev2_b1["asset_id"] = json!("EV-2");

        let mut fixture = demo_station(&DemoOptions::v1_1());
        fixture.graph = g.graph("1.1");
        fixture.pois = json!({ "pois": [plat5, ev2_1f, ev2_b1] });
        fixture.manifest.as_object_mut().unwrap().remove("portals");
        let pkg = LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).unwrap();
        let registry = AnchorRegistry::default();

        // 1. Numeric sign code "5" (both bare and `code:5`) resolves to Platform 5 (node 50), NOT node 5.
        assert_eq!(resolve(&pkg, &registry, "5").unwrap().node_id, Some(50));
        assert_eq!(resolve(&pkg, &registry, "code:5").unwrap().node_id, Some(50));
        // Explicit `code:` mode never falls back to arbitrary numeric graph node ids!
        assert_eq!(resolve(&pkg, &registry, "code:60").unwrap_err().code(), "unknown_anchor");
        // Explicit `node:5` still resolves graph node 5 directly.
        assert_eq!(resolve(&pkg, &registry, "node:5").unwrap().node_id, Some(5));

        // 2. Multi-floor "EV-2" without current_level context MUST return AmbiguousAnchor, never snap blindly.
        let err = resolve(&pkg, &registry, "EV-2").unwrap_err();
        assert_eq!(err.code(), "ambiguous_anchor");
        assert_eq!(resolve(&pkg, &registry, "code:EV-2").unwrap_err().code(), "ambiguous_anchor");

        // 3. With current_level context, multi-floor "EV-2" disambiguates cleanly to the matching floor!
        let level_1f = pkg.levels().index_of(LEVEL_1F.0).unwrap();
        let level_b1 = pkg.levels().index_of(LEVEL_B1.0).unwrap();
        let r_1f = resolve_with_context(&pkg, &registry, "code:EV-2", Some(level_1f)).unwrap();
        assert_eq!((r_1f.node_id, r_1f.level_id.as_str()), (Some(60), LEVEL_1F.0));
        let r_b1 = resolve_with_context(&pkg, &registry, "code:EV-2", Some(level_b1)).unwrap();
        assert_eq!((r_b1.node_id, r_b1.level_id.as_str()), (Some(61), LEVEL_B1.0));
    }
}
