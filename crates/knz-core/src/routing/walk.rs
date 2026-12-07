//! Walking cost from one origin to every POI, for "Nearest X".
//!
//! [`poi_walks`] runs one gate-frontier flood ([`astar::flood_tiers`]) and
//! reads each POI's arrival off it: real seconds and metres (never the
//! `prefer_indoor` objective), interpolated to where the POI sits on its
//! edge, plus how many fare gates the walk crosses and which one first.
//!
//! [`PoiCostCache`] keeps the last few per-POI tables so a burst of
//! keystrokes, chip taps and filter toggles floods the graph once.

use super::astar::{flood_tiers, RealCost, SearchSpec, TierRules, NO_GATE};
use super::graph::{EdgeIdx, NodeIdx, ZoneIdx, LEGACY_PAID_ZONE, NO_ASSET};
use super::overlay::GraphOverlayMask;
use super::{spec_for, Fence, Profile, RouteError, RouteRequest, RouteScratch};
use crate::package::levels::LevelIdx;
use crate::package::poi::Poi;
use crate::package::LoadedPackage;

/// How a POI is reached from the origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum WalkTier {
    /// Inside the origin's fare zone, through no fare gate.
    SameZone = 0,
    /// Through exactly one fare gate.
    OneGate = 1,
    /// Out of an island of the legacy paid zone and back into another one.
    IslandHop = 2,
    Unreachable = 3,
}

impl WalkTier {
    fn from_gates(gates: u8) -> Self {
        match gates {
            0 => Self::SameZone,
            1 => Self::OneGate,
            _ => Self::IslandHop,
        }
    }

    pub fn gate_crossings(self) -> Option<u8> {
        (self != Self::Unreachable).then_some(self as u8)
    }

    /// `"same_zone" | "via_gate" | "unreachable"`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameZone => "same_zone",
            Self::OneGate | Self::IslandHop => "via_gate",
            Self::Unreachable => "unreachable",
        }
    }
}

/// Walk from the origin to one POI. 16 bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoiWalk {
    /// Real seconds: connector speeds, elevator waits, gates, congestion.
    /// Never weighted by `prefer_indoor`. `INFINITY` when unreachable.
    pub walk_s: f32,
    /// Real walked metres. `INFINITY` when unreachable.
    pub walk_m: f32,
    /// First fare gate crossed (an edge index), if any.
    gate: EdgeIdx,
    /// Outdoor metres, saturating.
    pub outdoor_m: u16,
    pub tier: WalkTier,
}

impl PoiWalk {
    pub const UNREACHABLE: Self = Self { walk_s: f32::INFINITY, walk_m: f32::INFINITY, gate: NO_GATE, outdoor_m: 0, tier: WalkTier::Unreachable };

    pub fn reachable(&self) -> bool {
        self.tier != WalkTier::Unreachable
    }

    /// The first fare gate the walk crosses.
    pub fn gate(&self) -> Option<EdgeIdx> {
        (self.gate != NO_GATE).then_some(self.gate)
    }

    fn from_real(real: RealCost, extra_s: f32, extra_m: f32, extra_outdoor_m: f32) -> Self {
        Self {
            walk_s: real.seconds + extra_s,
            walk_m: real.metres + extra_m,
            gate: real.gate,
            outdoor_m: (real.outdoor_m + extra_outdoor_m).round().clamp(0.0, f32::from(u16::MAX)) as u16,
            tier: WalkTier::from_gates(real.tier),
        }
    }
}

/// Walk to every POI of `pkg` from `req.from` under `req`'s profile,
/// `prefer_indoor` and width (`req.to` and `req.fare_policy` are ignored:
/// the flood always uses the gate-frontier rules).
pub fn poi_walks(pkg: &LoadedPackage, mask: &GraphOverlayMask, scratch: &mut RouteScratch, req: &RouteRequest) -> Result<Vec<PoiWalk>, RouteError> {
    poi_walks_with(pkg, mask, scratch, req, true)
}

/// [`poi_walks`] as if nothing were out of service: tells "blocked by an
/// outage" apart from "never reachable this way" (ADR-05).
pub fn poi_walks_ignoring_outages(
    pkg: &LoadedPackage,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    req: &RouteRequest,
) -> Result<Vec<PoiWalk>, RouteError> {
    poi_walks_with(pkg, mask, scratch, req, false)
}

/// True when `poi` is a lift, escalator or gate whose own connector is out
/// of service right now.
pub fn out_of_service(pkg: &LoadedPackage, mask: &GraphOverlayMask, poi: &Poi) -> bool {
    use crate::search::category::PoiCategory;
    if !matches!(poi.category, PoiCategory::Elevator | PoiCategory::Escalator | PoiCategory::Gate) {
        return false;
    }
    let graph = pkg.graph();
    let blocked = |edge: EdgeIdx| {
        let e = graph.edge(edge);
        (e.connector.is_some() || e.fare_gate) && e.asset != NO_ASSET && mask.is_blocked(e.asset)
    };
    poi.edge.is_some_and(blocked) || graph.forward.out(poi.node).iter().any(|arc| blocked(arc.edge))
}

fn poi_walks_with(
    pkg: &LoadedPackage,
    mask: &GraphOverlayMask,
    scratch: &mut RouteScratch,
    req: &RouteRequest,
    outages: bool,
) -> Result<Vec<PoiWalk>, RouteError> {
    let graph = pkg.graph();
    if req.from as usize >= graph.node_count() {
        return Err(RouteError::UnknownNode(req.from));
    }
    let base = spec_for(graph, mask, req);
    let spec = SearchSpec { h_scale: 0.0, block_bits: if outages { base.block_bits } else { 0 }, ..base };
    let origin_zone = graph.node_zone(req.from);
    let rules = TierRules { origin_zone, legacy_islands: origin_zone != 0 && &*graph.zones()[origin_zone as usize] == LEGACY_PAID_ZONE };
    flood_tiers(&graph.forward, graph.node_zones(), mask, &spec, rules, scratch, req.from);

    let rank = |c: &RealCost| (c.tier, c.g);
    Ok(pkg
        .pois()
        .all()
        .iter()
        .map(|poi| {
            let at_node = scratch.real(poi.node).map(|real| (rank(&real), PoiWalk::from_real(real, 0.0, 0.0, 0.0)));
            // Arrive where the POI sits along its edge, from whichever end is cheaper.
            let along = poi.edge.zip(poi.offset_t).and_then(|(edge, t)| {
                let e = graph.edge(edge);
                let multiplier = mask.edge_multiplier[edge as usize];
                let seconds = (e.time_s - e.boarding_s) * multiplier;
                [(e.from, t), (e.to, 1.0 - t)]
                    .into_iter()
                    .filter_map(|(end, share)| {
                        let real = scratch.real(end)?;
                        let outdoor = if e.outdoor { e.cost_m * share } else { 0.0 };
                        let g = real.g + f64::from(share * if spec.time_weighted { seconds } else { e.cost_m });
                        Some(((real.tier, g), PoiWalk::from_real(real, share * seconds, share * e.cost_m, outdoor)))
                    })
                    .min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal))
            });
            match (at_node, along) {
                (_, Some((_, walk))) => walk,
                (Some((_, walk)), None) => walk,
                (None, None) => PoiWalk::UNREACHABLE,
            }
        })
        .collect())
}

/// Moves of the origin shorter than this reuse the cached flood, so PDR
/// jitter does not re-flood the station every second.
pub const ORIGIN_JITTER_M: f32 = 4.0;
/// Heap ceiling of a [`PoiCostCache`].
pub const CACHE_MAX_BYTES: usize = 64 * 1024;
const CACHE_SLOTS: usize = 4;

/// What a cached table was computed for, apart from the origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkKey {
    pub fence: Fence,
    pub profile: Profile,
    pub prefer_indoor: bool,
    pub min_width_m: Option<f32>,
}

impl WalkKey {
    pub fn new(fence: Fence, req: &RouteRequest) -> Self {
        Self { fence, profile: req.profile, prefer_indoor: req.prefer_indoor, min_width_m: req.min_width_m }
    }
}

/// Where the traveller is: the snapped node and the raw point it came from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WalkOrigin {
    pub node: NodeIdx,
    pub xyz: [f32; 3],
    pub level: LevelIdx,
    pub zone: ZoneIdx,
}

#[derive(Debug)]
struct Slot {
    key: WalkKey,
    origin: WalkOrigin,
    used: u64,
    walks: Vec<PoiWalk>,
}

/// Up to four per-POI walk tables, least recently used evicted, never more
/// than [`CACHE_MAX_BYTES`] of tables.
#[derive(Debug, Default)]
pub struct PoiCostCache {
    slots: Vec<Slot>,
    clock: u64,
    /// The last table, when one is too large to cache.
    uncached: Vec<PoiWalk>,
}

impl PoiCostCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// How many tables of `pois` entries fit the byte budget (at most four).
    pub fn capacity_for(pois: usize) -> usize {
        let table = pois.max(1) * std::mem::size_of::<PoiWalk>();
        (CACHE_MAX_BYTES / table).min(CACHE_SLOTS)
    }

    /// Bytes held by cached tables.
    pub fn heap_bytes(&self) -> usize {
        self.slots.iter().map(|s| s.walks.capacity() * std::mem::size_of::<PoiWalk>()).sum()
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.uncached = Vec::new();
    }

    fn find(&self, key: &WalkKey, origin: &WalkOrigin) -> Option<usize> {
        self.slots.iter().position(|slot| {
            slot.key == *key
                && (slot.origin.node == origin.node
                    || (slot.origin.level == origin.level && slot.origin.zone == origin.zone && dist(slot.origin.xyz, origin.xyz) <= ORIGIN_JITTER_M))
        })
    }

    /// The table for `origin` under `key`, computed by `compute` on a miss.
    pub fn get_or_compute<E>(&mut self, key: WalkKey, origin: WalkOrigin, compute: impl FnOnce() -> Result<Vec<PoiWalk>, E>) -> Result<&[PoiWalk], E> {
        self.clock += 1;
        // Tables computed against an older package or overlay never match again.
        self.slots.retain(|slot| slot.key.fence == key.fence);
        if let Some(i) = self.find(&key, &origin) {
            self.slots[i].used = self.clock;
            return Ok(&self.slots[i].walks);
        }
        let walks = compute()?;
        let capacity = Self::capacity_for(walks.len());
        if capacity == 0 {
            self.uncached = walks;
            return Ok(&self.uncached);
        }
        if self.slots.len() >= capacity {
            let oldest = (0..self.slots.len()).min_by_key(|&i| self.slots[i].used).unwrap_or(0);
            self.slots.swap_remove(oldest);
        }
        self.slots.push(Slot { key, origin, used: self.clock, walks });
        Ok(self.slots.last().map_or(&[][..], |slot| &slot.walks[..]))
    }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    (dx * dx + dy * dy + dz * dz).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn walk(s: f32) -> PoiWalk {
        PoiWalk { walk_s: s, walk_m: s, gate: NO_GATE, outdoor_m: 0, tier: WalkTier::SameZone }
    }

    fn key() -> WalkKey {
        WalkKey { fence: Fence { package_generation: 1, overlay_revision: 0 }, profile: Profile::Fastest, prefer_indoor: false, min_width_m: None }
    }

    fn origin(node: NodeIdx, x: f32) -> WalkOrigin {
        WalkOrigin { node, xyz: [x, 0.0, 0.0], level: 0, zone: 0 }
    }

    #[test]
    fn poi_walk_is_sixteen_bytes() {
        assert_eq!(std::mem::size_of::<PoiWalk>(), 16);
    }

    #[test]
    fn jitter_under_four_metres_reuses_the_flood() {
        let mut cache = PoiCostCache::new();
        let floods = std::cell::Cell::new(0);
        let get = |cache: &mut PoiCostCache, o: WalkOrigin| {
            cache
                .get_or_compute::<()>(key(), o, || {
                    floods.set(floods.get() + 1);
                    Ok(vec![walk(1.0); 10])
                })
                .map(<[PoiWalk]>::len)
                .unwrap()
        };
        get(&mut cache, origin(1, 0.0));
        // PDR drift snaps to another node 3.5 m away: no new flood.
        get(&mut cache, origin(2, 3.5));
        assert_eq!(floods.get(), 1);
        // 4.5 m away is a new origin.
        get(&mut cache, origin(3, 4.5));
        assert_eq!(floods.get(), 2);
        // Another fare zone never shares a flood, however close.
        get(&mut cache, WalkOrigin { zone: 1, ..origin(4, 0.5) });
        assert_eq!(floods.get(), 3);
    }

    #[test]
    fn a_new_fence_invalidates_every_table() {
        let mut cache = PoiCostCache::new();
        cache.get_or_compute::<()>(key(), origin(1, 0.0), || Ok(vec![walk(1.0)])).unwrap();
        let moved = WalkKey { fence: Fence { package_generation: 1, overlay_revision: 1 }, ..key() };
        let mut flooded = false;
        cache
            .get_or_compute::<()>(moved, origin(1, 0.0), || {
                flooded = true;
                Ok(vec![walk(2.0)])
            })
            .unwrap();
        assert!(flooded);
        assert_eq!(cache.len(), 1);
    }

    #[test]
    fn footprint_never_exceeds_64_kib() {
        for pois in [1, 400, 800, 1_000, 1_024, 1_025, 4_000, 20_000] {
            let mut cache = PoiCostCache::new();
            for i in 0..8u32 {
                cache.get_or_compute::<()>(key(), origin(i, i as f32 * 10.0), || Ok(vec![walk(1.0); pois])).unwrap();
            }
            assert!(cache.heap_bytes() <= CACHE_MAX_BYTES, "{pois} POIs: {} bytes", cache.heap_bytes());
            assert!(cache.len() <= 4);
        }
        assert_eq!(PoiCostCache::capacity_for(800), 4);
        assert_eq!(PoiCostCache::capacity_for(20_000), 0);
    }

    #[test]
    fn least_recently_used_table_is_evicted() {
        let mut cache = PoiCostCache::new();
        let floods = std::cell::Cell::new(0);
        let get = |cache: &mut PoiCostCache, node: NodeIdx| {
            cache
                .get_or_compute::<()>(key(), origin(node, node as f32 * 100.0), || {
                    floods.set(floods.get() + 1);
                    Ok(vec![walk(1.0); 4])
                })
                .unwrap()
                .len()
        };
        for node in 0..4 {
            get(&mut cache, node);
        }
        get(&mut cache, 0); // touch 0
        get(&mut cache, 9); // evicts 1
        get(&mut cache, 0);
        assert_eq!(floods.get(), 5);
        get(&mut cache, 1);
        assert_eq!(floods.get(), 6);
    }
}
