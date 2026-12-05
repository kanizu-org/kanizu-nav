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
//! An `ext:` code that only names a storey (`floors[].external_codes`)
//! locks the floor without moving the traveller along it.

use knz_core::package::levels::LevelIdx;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::NodeIdx;
use knz_core::routing::spatial::LevelScope;
use serde::{Deserialize, Serialize};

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
        anchors.sort_by(|a, b| a.anchor_id.cmp(&b.anchor_id));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AnchorMatch {
    Registry,
    Node,
    Unit,
    Poi,
    /// Only a storey: the floor is locked, the position is kept.
    FloorCode,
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
        facing_deg: spec.facing_deg,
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

/// Resolves a scanned QR / NFC payload.
pub fn resolve(pkg: &LoadedPackage, registry: &AnchorRegistry, payload: &str) -> Result<ResolvedAnchor, PositionError> {
    let payload = payload.trim();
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
