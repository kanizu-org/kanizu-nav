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

    fn by_external_code(&self, code: &str) -> Option<&AnchorSpec> {
        self.anchors.iter().find(|a| a.external_codes.iter().any(|c| c == code))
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
    }
}

const URI_PREFIXES: [&str; 2] = ["knznav://anchor?", "stanavi://anchor?"];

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

/// A sign URI as the prefix form it stands for, and the facing it gives.
/// `None` when `payload` is not an anchor URI at all.
fn parse_uri(payload: &str) -> Option<Result<(String, Option<f32>), PositionError>> {
    let prefix = URI_PREFIXES.iter().find(|p| payload.get(..p.len()).is_some_and(|h| h.eq_ignore_ascii_case(p)))?;
    let query = &payload[prefix.len()..];
    let invalid = |reason: &str| PositionError::InvalidInput(format!("anchor URI {payload:?}: {reason}"));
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
            Ok([canonical]) => Ok((canonical, facing)),
            Err(_) => Err(invalid("give exactly one of anchor, node, unit, poi and code")),
        }
    };
    Some(parse())
}

/// Resolves a scanned QR / NFC payload.
pub fn resolve(pkg: &LoadedPackage, registry: &AnchorRegistry, payload: &str) -> Result<ResolvedAnchor, PositionError> {
    let payload = payload.trim();
    if let Some(uri) = parse_uri(payload) {
        let (canonical, facing) = uri?;
        let mut resolved = resolve(pkg, registry, &canonical)?;
        resolved.facing_deg = facing.or(resolved.facing_deg);
        return Ok(resolved);
    }
    let unknown = || PositionError::UnknownAnchor(payload.to_owned());
    if let Some(spec) = registry.by_id(payload) {
        return resolve_spec(pkg, spec);
    }
    let graph = pkg.graph();
    if let Some((scheme, rest)) = payload.split_once(':') {
        match scheme {
            "anchor" => return registry.by_id(rest).ok_or_else(unknown).and_then(|spec| resolve_spec(pkg, spec)),
            "node" => {
                let id: u32 = rest.parse().map_err(|_| unknown())?;
                return graph.node_index(id).map(|n| at_node(pkg, n, AnchorMatch::Node)).ok_or(PositionError::UnknownNode(id));
            }
            "unit" => return node_by_unit(pkg, rest).map(|n| at_node(pkg, n, AnchorMatch::Unit)).ok_or_else(unknown),
            "poi" => return node_by_poi(pkg, rest).map(|n| at_node(pkg, n, AnchorMatch::Poi)).ok_or_else(|| PositionError::UnknownPoi(rest.to_owned())),
            "ext" => {
                if let Some(spec) = registry.by_external_code(rest) {
                    return resolve_spec(pkg, spec);
                }
                let level = floor_code(pkg, rest).ok_or_else(unknown)?;
                return Ok(ResolvedAnchor {
                    anchor_id: None,
                    matched: AnchorMatch::FloorCode,
                    node: None,
                    node_id: None,
                    level,
                    level_id: pkg.levels().get(level).level_id.clone(),
                    facing_deg: None,
                });
            }
            _ => {}
        }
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

    fn canonical(payload: &str) -> Result<(String, Option<f32>), PositionError> {
        parse_uri(payload).expect("an anchor URI")
    }

    #[test]
    fn anchor_uris_map_onto_the_prefix_forms() {
        assert_eq!(canonical("knznav://anchor?anchor=QR-0001").unwrap(), ("anchor:QR-0001".into(), None));
        assert_eq!(canonical("knznav://anchor?node=210&h=450").unwrap(), ("node:210".into(), Some(90.0)));
        assert_eq!(canonical("knznav://anchor?unit=unit-ev%20b").unwrap(), ("unit:unit-ev b".into(), None));
        assert_eq!(canonical("KNZNAV://anchor?poi=poi-info").unwrap(), ("poi:poi-info".into(), None));
        assert_eq!(canonical("knznav://anchor?code=signage%3AINFO-1").unwrap(), ("ext:signage:INFO-1".into(), None));
        assert_eq!(canonical("knznav://anchor?code=2F&ns=signage&v=3").unwrap(), ("ext:signage:2F".into(), None));
        assert_eq!(canonical("stanavi://anchor?node=7").unwrap(), ("node:7".into(), None));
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
        ] {
            assert_eq!(canonical(bad).unwrap_err().code(), "invalid_request", "{bad}");
        }
        for not_a_uri in ["node:1", "knznav://route?node=1", "QR-0001"] {
            assert!(parse_uri(not_a_uri).is_none(), "{not_a_uri}");
        }
    }
}
