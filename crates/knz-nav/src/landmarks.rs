//! Landmarks for turn banners, and which escalator of a bank to take.
//!
//! [`LandmarkIndex`] buckets every visible POI by canonical level and a
//! [`STRIP_M`]-wide north-south strip, so a query scans a few strips of one
//! floor. [`select`]
//! picks at most one landmark per step, once per route:
//!
//! - A turn gets the best-scoring POI in its forward cone: on the turn's
//!   floor, no more than [`LATERAL_M`] beside the incoming line, from
//!   [`AFTER_M`] before the vertex to [`AT_M`] past it. Within [`AT_M`] of
//!   the vertex it reads "at"; further back it reads "after" (pass it, then
//!   turn). Nothing is ever placed "before" the turn.
//! - A gate, connector or arrival gets the POI that *is* that object, so the
//!   map can pin it.
//!
//! Distances are measured to [`Poi::anchor_xy`]: the frontage a traveller
//! sees when the package has one, the POI's position otherwise.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use knz_core::guidance::{GuidedRoute, Maneuver, RouteTransition};
use knz_core::package::l10n::{is_kanji_signage_ja, CompactL10n, Lang};
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::Locale;
use knz_core::package::poi::{Poi, PoiIdx};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{ConnectorKind, EdgeIdx, NodeIdx, ZoneIdx};
use knz_core::search::category::PoiCategory;
use serde::Serialize;

/// A landmark this close to the turn vertex, along the path, is "at" it.
pub const AT_M: f32 = 4.0;
/// How far before the turn a landmark may stand and still read "after".
pub const AFTER_M: f32 = 10.0;
/// How far ahead of a turn vertex a prominent T-junction landmark may stand and read "before".
pub const BEFORE_M: f32 = 6.0;
/// Maximum lateral offset from the incoming axis for a T-junction "before" landmark.
pub const BEFORE_LATERAL_M: f32 = 2.5;
/// How far beside the incoming path a landmark may stand.
pub const LATERAL_M: f32 = 6.0;
/// Minimum straight `Continue` leg length (metres) that gets a mid-leg confirmation landmark.
pub const MID_LEG_MIN_M: f64 = 25.0;
/// Maximum cognitive chunk size (steps per chunk) for turn-list summaries.
pub const MAX_CHUNK_STEPS: usize = 5;
/// The forward cone opens this far behind the furthest "after" landmark.
const CONE_APEX_BACK_M: f32 = 2.0;
/// `cos 75°`: the forward cone's half angle.
const CONE_COS: f32 = 0.26;
/// A gate, connector or destination POI within this of its step.
const OBJECT_RADIUS_M: f32 = 8.0;
/// Below this a landmark is not worth naming.
const MIN_SCORE: f32 = 0.12;
/// Width of one index strip.
const STRIP_M: f32 = 16.0;
/// Escalator mouths within this of ours belong to the same bank.
const BANK_RADIUS_M: f32 = 5.0;
/// `cos 30°`: escalators in a bank run (anti)parallel.
const BANK_PARALLEL_COS: f32 = 0.87;
/// Minimum `|frontage_xy - xyz|` (metres) for a POI's outward frontage normal to be defined.
const FRONTAGE_MIN_OFFSET_M: f32 = 0.5;
/// Dot-product cutoff below which a POI's `frontage_xy` opens away from the viewer.
const FRONTAGE_BACKFACE_DOT: f32 = -0.35;
/// Same-floor walking detour multiplier over straight-line Euclidean distance.
const VISIBILITY_DETOUR_RATIO: f32 = 2.2;
/// Additive slack (metres) on the same-floor walking detour budget.
const VISIBILITY_DETOUR_SLACK_M: f32 = 6.0;
/// Hard cap (metres) on the bounded same-floor Dijkstra wall-occlusion radius.
const VISIBILITY_MAX_WALK_M: f32 = 32.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// At the decision point.
    At,
    /// Passed shortly before the decision point.
    After,
    /// Directly ahead across a T-junction (`AT_M < along <= BEFORE_M`, `|lateral| <= BEFORE_LATERAL_M`).
    Before,
}

/// One chosen landmark, with what the phrase table needs to name it.
#[derive(Debug, Clone, PartialEq)]
pub struct Landmark {
    pub poi: PoiIdx,
    pub id: String,
    pub name: CompactL10n,
    pub category_name: Option<CompactL10n>,
    pub code: Option<String>,
    pub relation: Relation,
    /// On the traveller's left as they approach.
    pub left: bool,
}

impl Landmark {
    /// Display name for `locale`, resolving cross-language `category_name` from
    /// [`CompactL10n`] when the POI's own name has no entry for `locale` and
    /// either matches the category label or lacks any readable fallback.
    pub fn display_name(&self, locale: Locale) -> &str {
        let lang = locale.as_lang();
        if let Some(authored) = self.name.authored(lang) {
            return authored;
        }
        if let Some(code) = self.code.as_deref().filter(|&c| c == self.name.ja()) {
            return code;
        }
        if let Some(cat) = &self.category_name {
            if let Some(cat_text) = cat.authored(lang) {
                let is_zh_kanji = matches!(lang, Lang::ZhHant | Lang::ZhHans) && self.name.ja_is_signage() && is_kanji_signage_ja(self.name.ja());
                if self.name.ja() == cat.ja() || self.name.is_generic() || (self.name.authored(Lang::En).is_none() && !is_zh_kanji) {
                    return cat_text;
                }
            }
        }
        self.name.get(lang)
    }

    /// Spoken name for TTS: uses `ja-Hira` reading on Japanese when authored,
    /// falling back to [`Self::display_name`].
    pub fn spoken_name(&self, locale: Locale) -> &str {
        if locale == Locale::Ja {
            if let Some(reading) = self.name.reading() {
                return reading;
            }
            if let Some(cat) = &self.category_name {
                if self.name.ja() == cat.ja() {
                    if let Some(reading) = cat.reading() {
                        return reading;
                    }
                }
            }
        }
        self.display_name(locale)
    }

    /// Physical Japanese signage second line: only on non-Japanese locales,
    /// only when `ja` is a real sign and differs from the displayed name.
    pub fn anchor_ja(&self, locale: Locale) -> Option<&str> {
        if locale == Locale::Ja || !self.name.ja_is_signage() || self.name.ja().is_empty() {
            return None;
        }
        let shown = self.display_name(locale);
        (shown != self.name.ja()).then(|| self.name.ja())
    }
}

/// Which escalator of a side-by-side bank the route takes, counted left to
/// right as the traveller walks up to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct EscalatorBank {
    pub index: u8,
    pub count: u8,
}

#[derive(Debug, Clone, Copy)]
struct Entry {
    x: f32,
    y: f32,
    poi: PoiIdx,
}

/// Visible POIs bucketed by `(canonical level, strip)`: a uniform grid of
/// [`STRIP_M`]-wide north-south strips per floor.
#[derive(Debug, Clone, Default)]
pub struct LandmarkIndex {
    /// West edge of strip 0.
    x0: f32,
    strips: usize,
    /// Bucket `level * strips + strip`.
    cells: Vec<Vec<Entry>>,
}

impl LandmarkIndex {
    pub fn build(pkg: &LoadedPackage) -> Self {
        let (levels, pois) = (pkg.levels(), pkg.pois().all());
        let visible = || pois.iter().enumerate().filter(|(_, p)| !p.hidden);
        let (x0, x1) = visible().fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), (_, p)| (lo.min(p.anchor_xy()[0]), hi.max(p.anchor_xy()[0])));
        // `as` saturates: an empty or degenerate span is one strip.
        let strips = (((x1 - x0) / STRIP_M) as usize).min(4095) + 1;
        let mut index = Self { x0, strips, cells: vec![Vec::new(); levels.len() * strips] };
        for (i, p) in visible() {
            let [x, y] = p.anchor_xy();
            let level = levels.canonical(p.level);
            let k = index.bucket(level, x);
            index.cells[k].push(Entry { x, y, poi: i as PoiIdx });
        }
        index
    }

    pub fn len(&self) -> usize {
        self.cells.iter().map(Vec::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn bucket(&self, level: LevelIdx, x: f32) -> usize {
        // `as` saturates: west of the grid is strip 0.
        level as usize * self.strips + (((x - self.x0) / STRIP_M) as usize).min(self.strips - 1)
    }

    /// POIs on canonical `level` within the square of half-side `r` around `c`.
    fn near(&self, level: LevelIdx, c: [f32; 2], r: f32) -> impl Iterator<Item = &Entry> {
        let (lo, hi) = (self.bucket(level, c[0] - r), self.bucket(level, c[0] + r));
        let cells = self.cells.get(lo..=hi).unwrap_or(&[]);
        cells.iter().flatten().filter(move |e| (e.x - c[0]).abs() <= r && (e.y - c[1]).abs() <= r)
    }
}

fn category_tier(category: PoiCategory) -> f32 {
    use PoiCategory::*;
    match category {
        Gate | Exit | Platform => 0.9,
        Information | Ticketing | Elevator => 0.7,
        Restroom | Locker | Escalator | Stairs | Walkway | Atm | Aed | FirstAid | NursingRoom | WaitingRoom | Bus | Taxi => 0.5,
        Food | Shop | Room => 0.35,
        _ => 0.2,
    }
}

/// How well `poi` serves as a landmark, before geometry. `None` when its
/// name is a generic label ("Shop") with no sign code to stand in for it.
pub fn quality(poi: &Poi) -> Option<f32> {
    if poi.name_generic && poi.signage_code.is_none() {
        return None;
    }
    let mut score = poi.salience.unwrap_or_else(|| category_tier(poi.category));
    if poi.signage_code.is_some() {
        score += 0.25;
    }
    if poi.name_machine {
        score *= 0.6;
    }
    Some(score * (0.8 + 0.05 * poi.priority.clamp(0.0, 8.0)))
}

fn landmark(pkg: &LoadedPackage, poi: PoiIdx, relation: Relation, left: bool) -> Landmark {
    let p = pkg.pois().get(poi);
    // A generic name only gets here with a sign code; the code is what the traveller reads.
    let name = match (&p.signage_code, p.name_generic) {
        (Some(code), true) => CompactL10n::same(code),
        _ => p.name.clone(),
    };
    Landmark { poi, id: p.id.clone(), name, category_name: p.kind.clone(), code: p.signage_code.clone(), relation, left }
}

/// Reusable epoch-stamped scratch buffer for bounded same-floor visibility checks
/// during route-start [`select`] (never touched per frame).
#[derive(Default)]
struct VisibilityScratch {
    stamp: Vec<u32>,
    best: Vec<f32>,
    epoch: u32,
    heap: BinaryHeap<Reverse<(u32, NodeIdx)>>,
}

impl VisibilityScratch {
    fn begin(&mut self, node_count: usize) -> u32 {
        if self.stamp.len() != node_count {
            self.stamp = vec![0; node_count];
            self.best = vec![0.0; node_count];
            self.epoch = 0;
        }
        if self.epoch == u32::MAX {
            self.stamp.fill(0);
            self.epoch = 0;
        }
        self.epoch += 1;
        self.heap.clear();
        self.epoch
    }
}

#[inline]
fn dist_key(d: f32) -> u32 {
    if d <= 0.0 {
        0
    } else {
        d.to_bits()
    }
}

/// Nearest same-floor route node to `xy` among `fallback` and the endpoints of `hop_edge`.
fn nearest_route_node(pkg: &LoadedPackage, level: LevelIdx, hop_edge: Option<EdgeIdx>, fallback: NodeIdx, xy: [f32; 2]) -> NodeIdx {
    let (graph, levels) = (pkg.graph(), pkg.levels());
    let mut best = fallback;
    let mut best_d2 = {
        let p = graph.node_xyz(fallback);
        let (dx, dy) = (p[0] - xy[0], p[1] - xy[1]);
        dx * dx + dy * dy
    };
    if let Some(edge_idx) = hop_edge {
        let e = graph.edge(edge_idx);
        for cand in [e.from, e.to] {
            if !levels.same_floor(level, graph.node_level(cand)) {
                continue;
            }
            let p = graph.node_xyz(cand);
            let (dx, dy) = (p[0] - xy[0], p[1] - xy[1]);
            let d2 = dx * dx + dy * dy;
            if d2 < best_d2 {
                best_d2 = d2;
                best = cand;
            }
        }
    }
    best
}

/// Zero-schema line-of-sight / wall-occlusion filter for turn and mid-leg landmarks:
/// 1. Rejects POIs across a fare-zone barrier (`poi.zone != v_zone`, except gates).
/// 2. Rejects POIs whose authored `frontage_xy` opens away from the viewer.
/// 3. Runs a bounded same-floor walking Dijkstra (`<= min(euclid * 2.2 + 6, 32) m`)
///    to reject POIs behind solid walls or disconnected parallel corridors.
#[allow(clippy::too_many_arguments)]
fn is_landmark_visible(
    pkg: &LoadedPackage,
    scratch: &mut VisibilityScratch,
    v_level: LevelIdx,
    hop_edge: Option<EdgeIdx>,
    viewer_xy: [f32; 2],
    v_node: NodeIdx,
    v_zone: ZoneIdx,
    poi: &Poi,
) -> bool {
    // 1. Fare-zone barrier rejection.
    if poi.zone != v_zone && poi.category != PoiCategory::Gate {
        return false;
    }

    // 2. Back-facing frontage rejection.
    if let Some(frontage) = poi.frontage_xy {
        let (fdx, fdy) = (frontage[0] - poi.xyz[0], frontage[1] - poi.xyz[1]);
        let flen = fdx.hypot(fdy);
        if flen >= FRONTAGE_MIN_OFFSET_M {
            let (vdx, vdy) = (viewer_xy[0] - frontage[0], viewer_xy[1] - frontage[1]);
            let vlen = vdx.hypot(vdy);
            if vlen >= 0.25 && (fdx * vdx + fdy * vdy) / (flen * vlen) < FRONTAGE_BACKFACE_DOT {
                return false;
            }
        }
    }

    // 3. Bounded same-floor graph-detour wall-occlusion test.
    let graph = pkg.graph();
    let on_hop_edge = hop_edge.is_some_and(|edge_idx| {
        if poi.edge == Some(edge_idx) {
            return true;
        }
        let e = graph.edge(edge_idx);
        !e.fare_gate && (poi.node == e.from || poi.node == e.to || poi.entrances.contains(&e.from) || poi.entrances.contains(&e.to))
    });
    if poi.node == v_node
        || poi.entrances.contains(&v_node)
        || on_hop_edge
        || poi.unit_id.as_deref().is_some_and(|u| graph.node_unit_id(v_node) == Some(u))
    {
        return true;
    }

    let anchor = poi.anchor_xy();
    let euclid_d = (anchor[0] - viewer_xy[0]).hypot(anchor[1] - viewer_xy[1]);

    let levels = pkg.levels();
    let max_walk = (euclid_d * VISIBILITY_DETOUR_RATIO + VISIBILITY_DETOUR_SLACK_M).min(VISIBILITY_MAX_WALK_M);
    let epoch = scratch.begin(graph.node_count());

    let dist_to_node = |node: NodeIdx| {
        let p = graph.node_xyz(node);
        (p[0] - viewer_xy[0]).hypot(p[1] - viewer_xy[1])
    };
    let seed = |scratch: &mut VisibilityScratch, node: NodeIdx, dist: f32| {
        if dist <= max_walk && levels.same_floor(v_level, graph.node_level(node)) {
            let i = node as usize;
            if scratch.stamp[i] != epoch || dist < scratch.best[i] {
                scratch.stamp[i] = epoch;
                scratch.best[i] = dist;
                scratch.heap.push(Reverse((dist_key(dist), node)));
            }
        }
    };

    let d_v = dist_to_node(v_node);
    if d_v <= 0.25 {
        seed(scratch, v_node, 0.0);
    } else {
        seed(scratch, v_node, d_v);
        if let Some(edge_idx) = hop_edge {
            let e = graph.edge(edge_idx);
            seed(scratch, e.from, dist_to_node(e.from));
            seed(scratch, e.to, dist_to_node(e.to));
        }
    }

    while let Some(Reverse((bits, cur))) = scratch.heap.pop() {
        let d = f32::from_bits(bits);
        if d > scratch.best[cur as usize] || d > max_walk {
            continue;
        }
        if cur == poi.node || poi.entrances.contains(&cur) {
            return true;
        }
        for (edge_idx, next) in graph.node_edges(cur) {
            let edge = graph.edge(edge_idx);
            let is_vertical = matches!(
                edge.connector,
                Some(ConnectorKind::Stairs | ConnectorKind::Escalator | ConnectorKind::Elevator | ConnectorKind::Ramp)
            );
            if is_vertical || !levels.same_floor(v_level, graph.node_level(next)) {
                continue;
            }
            let nd = d + edge.cost_m.max(0.0);
            if nd > max_walk {
                continue;
            }
            if edge.fare_gate {
                if poi.category == PoiCategory::Gate && (next == poi.node || poi.entrances.contains(&next)) {
                    return true;
                }
                continue;
            }
            let ni = next as usize;
            if scratch.stamp[ni] != epoch || nd < scratch.best[ni] {
                scratch.stamp[ni] = epoch;
                scratch.best[ni] = nd;
                scratch.heap.push(Reverse((dist_key(nd), next)));
            }
        }
    }
    false
}

/// One landmark (or none) per step of `route`.
pub fn select(pkg: &LoadedPackage, index: &LandmarkIndex, route: &GuidedRoute) -> Vec<Option<Landmark>> {
    let mut scratch = VisibilityScratch::default();
    (0..route.steps.len())
        .map(|i| {
            let step = &route.steps[i];
            let (a, z) = (step.point_range.0 as usize, step.point_range.1 as usize);
            let object = |category: Option<PoiCategory>, at: usize, radius: f32| object_anchor(pkg, index, route, category, at, radius);
            match step.maneuver {
                Maneuver::TurnLeft | Maneuver::TurnRight | Maneuver::SlightLeft | Maneuver::SlightRight | Maneuver::UTurn => {
                    turn_anchor(pkg, index, route, i, &mut scratch)
                }
                Maneuver::Continue if step.distance_m >= MID_LEG_MIN_M => mid_leg_anchor(pkg, index, route, i, &mut scratch),
                Maneuver::PassTicketGate => object(Some(PoiCategory::Gate), (a + z) / 2, OBJECT_RADIUS_M),
                Maneuver::TakeElevator => object(Some(PoiCategory::Elevator), a, OBJECT_RADIUS_M),
                Maneuver::TakeEscalator => object(Some(PoiCategory::Escalator), a, OBJECT_RADIUS_M),
                Maneuver::TakeStairs => object(Some(PoiCategory::Stairs), a, OBJECT_RADIUS_M),
                Maneuver::Arrive => object(None, z, AT_M),
                _ => None,
            }
        })
        .collect()
}

fn object_anchor(pkg: &LoadedPackage, index: &LandmarkIndex, route: &GuidedRoute, category: Option<PoiCategory>, at: usize, radius: f32) -> Option<Landmark> {
    let point = route.points.get(at)?;
    let level = pkg.levels().canonical(point.level);
    let c = [point.xyz[0], point.xyz[1]];
    let mut best: Option<(f32, PoiIdx)> = None;
    for e in index.near(level, c, radius) {
        let poi = pkg.pois().get(e.poi);
        let dist = (e.x - c[0]).hypot(e.y - c[1]);
        if dist > radius || category.is_some_and(|k| poi.category != k) {
            continue;
        }
        let Some(q) = quality(poi) else { continue };
        let score = q * (1.0 - dist / (2.0 * radius));
        if best.is_none_or(|(s, _)| score > s) {
            best = Some((score, e.poi));
        }
    }
    best.map(|(_, poi)| landmark(pkg, poi, Relation::At, false))
}

/// Where step `i` turns: its floor, the vertex, the unit incoming direction
/// and how far back along the incoming leg "after" may reach.
///
/// Off a lift or escalator the traveller faces the authored exit axis and
/// has walked nothing on this floor yet, so nothing behind the doors counts.
fn turn_frame(pkg: &LoadedPackage, route: &GuidedRoute, i: usize) -> Option<(LevelIdx, [f32; 2], [f32; 2], f32)> {
    let v_idx = route.steps[i].point_range.0 as usize;
    let v = route.points.get(v_idx)?;
    let frame = |u: [f32; 2], back: f32| Some((pkg.levels().canonical(v.level), [v.xyz[0], v.xyz[1]], u, back));
    let exit = route.transitions.iter().find(|t| t.step_indices.last().map(|&s| s + 1) == Some(i));
    if let Some(deg) = exit.and_then(|t| t.exit_bearing_deg) {
        // Compass bearing, clockwise from north, to `[east, north]`.
        let rad = deg.to_radians();
        return frame([rad.sin(), rad.cos()], 0.0);
    }
    let levels = pkg.levels();
    let back = (0..v_idx)
        .rev()
        .map(|j| &route.points[j])
        .take_while(|p| levels.same_floor(p.level, v.level))
        .find(|p| (v.xyz[0] - p.xyz[0]).hypot(v.xyz[1] - p.xyz[1]) >= 2.0)?;
    let (dx, dy) = (v.xyz[0] - back.xyz[0], v.xyz[1] - back.xyz[1]);
    let len = dx.hypot(dy);
    // A shaft or flight's length is not ground walked on this floor.
    let prev_leg = i.checked_sub(1).map(|p| &route.steps[p]).filter(|s| s.floor_change.is_none()).map_or(0.0, |s| s.distance_m as f32);
    frame([dx / len, dy / len], prev_leg.min(AFTER_M))
}

/// `(along, lateral)` of `p` from `v` in the frame of unit direction `u`;
/// lateral is positive to the left.
pub fn track_offset(v: [f32; 2], u: [f32; 2], p: [f32; 2]) -> (f32, f32) {
    let (dx, dy) = (p[0] - v[0], p[1] - v[1]);
    (dx * u[0] + dy * u[1], u[0] * dy - u[1] * dx)
}

/// Where a landmark at `(along, lateral)` from the vertex stands relative to
/// the turn, or `None` when it is outside the forward cone or too far off
/// the path. `back` is how far back along the incoming leg "after" reaches.
pub fn relation(along: f32, lateral: f32, back: f32) -> Option<Relation> {
    // The cone's apex sits behind the furthest "after" landmark, so a POI the
    // traveller has already passed by the time the banner shows is never named.
    let apex_along = along + back + CONE_APEX_BACK_M;
    // Nothing behind where the traveller started this leg: the route origin,
    // or the back wall of the lift they just stepped out of.
    if along < -back.max(0.5) || lateral.abs() > LATERAL_M || apex_along <= 0.0 || apex_along < CONE_COS * apex_along.hypot(lateral) {
        return None;
    }
    if along.abs() <= AT_M {
        Some(Relation::At)
    } else if along < -AT_M && along >= -back {
        Some(Relation::After)
    } else if along > AT_M && along <= BEFORE_M && lateral.abs() <= BEFORE_LATERAL_M {
        Some(Relation::Before)
    } else {
        None
    }
}

/// Picks a mid-leg confirmation landmark (`20%..80%` along the leg, within [`LATERAL_M`])
/// for a long straight `Maneuver::Continue` step (`>= MID_LEG_MIN_M`).
fn mid_leg_anchor(pkg: &LoadedPackage, index: &LandmarkIndex, route: &GuidedRoute, i: usize, scratch: &mut VisibilityScratch) -> Option<Landmark> {
    let step = route.steps.get(i)?;
    let (a, z) = (step.point_range.0 as usize, step.point_range.1 as usize);
    if z <= a || z >= route.points.len() || z >= route.cumulative_m.len() {
        return None;
    }
    let start_m = route.cumulative_m[a];
    let end_m = route.cumulative_m[z];
    let leg_len = end_m - start_m;
    if leg_len < MID_LEG_MIN_M {
        return None;
    }
    let win_lo = start_m + leg_len * 0.20;
    let win_hi = start_m + leg_len * 0.80;
    let level = pkg.levels().canonical(route.points[a].level);

    // Collect candidate POIs along segments intersecting the 20%..80% window.
    let mut best: Option<(f32, PoiIdx, bool)> = None;
    let mut seen: Vec<PoiIdx> = Vec::new();
    for seg in a..z {
        let m0 = route.cumulative_m[seg];
        let m1 = route.cumulative_m[seg + 1];
        if m1 < win_lo || m0 > win_hi {
            continue;
        }
        let p0 = route.points[seg].xyz;
        let p1 = route.points[seg + 1].xyz;
        let dx = p1[0] - p0[0];
        let dy = p1[1] - p0[1];
        let seg_len = dx.hypot(dy);
        if seg_len < 0.5 {
            continue;
        }
        let hop_idx = route.points[seg + 1].hop as usize;
        let hop_edge = route.hop_edges.get(hop_idx).copied();
        let v_zone = hop_edge
            .map(|e| pkg.graph().edge(e))
            .filter(|e| !e.fare_gate)
            .map_or_else(|| pkg.graph().node_zone(step.from_node), |e| e.zone);
        let mid = [(p0[0] + p1[0]) * 0.5, (p0[1] + p1[1]) * 0.5];
        let radius = seg_len * 0.5 + LATERAL_M;
        let u = [dx / seg_len, dy / seg_len];
        for e in index.near(level, mid, radius) {
            let (along, lateral) = track_offset([p0[0], p0[1]], u, [e.x, e.y]);
            if along < 0.0 || along > seg_len || lateral.abs() > LATERAL_M {
                continue;
            }
            let proj_m = m0 + f64::from(along);
            if proj_m < win_lo || proj_m > win_hi {
                continue;
            }
            if seen.contains(&e.poi) {
                continue;
            }
            let poi = pkg.pois().get(e.poi);
            let Some(q) = quality(poi) else { continue };
            let viewer_xy = [p0[0] + u[0] * along, p0[1] + u[1] * along];
            let v_node = nearest_route_node(pkg, level, hop_edge, step.from_node, viewer_xy);
            if !is_landmark_visible(pkg, scratch, level, hop_edge, viewer_xy, v_node, v_zone, poi) {
                continue;
            }
            seen.push(e.poi);
            let frac = ((proj_m - start_m) / leg_len) as f32;
            let center_bonus = 1.0 - 0.3 * ((frac - 0.5).abs() / 0.3).min(1.0);
            let score = q * (1.0 - lateral.abs() / (2.0 * LATERAL_M)) * center_bonus;
            if score >= MIN_SCORE && best.is_none_or(|(s, _, _)| score > s) {
                best = Some((score, e.poi, lateral > 0.0));
            }
        }
    }
    best.map(|(_, poi, left)| landmark(pkg, poi, Relation::At, left))
}

fn turn_anchor(pkg: &LoadedPackage, index: &LandmarkIndex, route: &GuidedRoute, i: usize, scratch: &mut VisibilityScratch) -> Option<Landmark> {
    let (level, v, u, back) = turn_frame(pkg, route, i)?;
    let step = &route.steps[i];
    let v_idx = step.point_range.0 as usize;
    let hop_idx = route.points.get(v_idx + 1).map(|p| p.hop as usize).unwrap_or_else(|| route.points[v_idx].hop as usize);
    let hop_edge = route.hop_edges.get(hop_idx).copied();
    let v_zone = hop_edge
        .map(|e| pkg.graph().edge(e))
        .filter(|e| !e.fare_gate)
        .map_or_else(|| pkg.graph().node_zone(step.from_node), |e| e.zone);
    let v_node = nearest_route_node(pkg, level, hop_edge, step.from_node, v);
    let reach = AFTER_M.max(BEFORE_M).hypot(LATERAL_M);
    let mut candidates: Vec<(PoiIdx, Relation, f32, bool, PoiCategory)> = Vec::new();
    for e in index.near(level, v, reach) {
        let (along, lateral) = track_offset(v, u, [e.x, e.y]);
        let Some(rel) = relation(along, lateral, back) else { continue };
        let poi = pkg.pois().get(e.poi);
        let Some(q) = quality(poi) else { continue };
        if !is_landmark_visible(pkg, scratch, level, hop_edge, v, v_node, v_zone, poi) {
            continue;
        }
        let dist = along.hypot(lateral);
        // ILNM weighting: pre-turn landmarks (`along <= 0`, visible as the traveller approaches)
        // are preferred (1.15x) over landmarks past the turn vertex (`along > 0`, 0.85x).
        let position_weight = if along <= 0.0 { 1.15 } else { 0.85 };
        let score = q * (1.0 - dist / (2.0 * reach)) * position_weight;
        candidates.push((e.poi, rel, score, lateral > 0.0, poi.category));
    }
    let mut best: Option<(f32, usize)> = None;
    for (k, c) in candidates.iter().enumerate() {
        // Two restrooms at one corner: "at the restroom" does not say which.
        let ambiguous = candidates.iter().filter(|o| o.4 == c.4).count() > 1;
        let score = c.2 * if ambiguous { 0.6 } else { 1.0 };
        if score >= MIN_SCORE && best.is_none_or(|(s, _)| score > s) {
            best = Some((score, k));
        }
    }
    best.map(|(_, k)| {
        let c = candidates[k];
        landmark(pkg, c.0, c.1, c.3)
    })
}

/// One cognitive step chunk (`<= MAX_CHUNK_STEPS` steps) for route summaries and turn lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepChunk {
    pub start_step: usize,
    pub end_step: usize,
    pub level_id: String,
}

/// Partitions `route.steps` into cognitive chunks of at most [`MAX_CHUNK_STEPS`] (5) steps,
/// opening a new chunk on floor changes so each chunk stays easy to hold in working memory.
pub fn chunk_steps(route: &GuidedRoute) -> Vec<StepChunk> {
    let steps = &route.steps;
    if steps.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut chunk_level = steps[0].level_id.as_str();
    for (i, step) in steps.iter().enumerate() {
        let count = i - start;
        let floor_changed = i > start && step.level_id != chunk_level;
        if count >= MAX_CHUNK_STEPS || floor_changed {
            chunks.push(StepChunk { start_step: start, end_step: i - 1, level_id: chunk_level.to_owned() });
            start = i;
            chunk_level = step.level_id.as_str();
        }
    }
    chunks.push(StepChunk { start_step: start, end_step: steps.len() - 1, level_id: chunk_level.to_owned() });
    chunks
}

/// The escalator bank position of each of `route`'s transitions.
pub fn escalator_banks(pkg: &LoadedPackage, route: &GuidedRoute) -> Vec<Option<EscalatorBank>> {
    route.transitions.iter().map(|tr| bank_for(pkg, tr)).collect()
}

fn bank_for(pkg: &LoadedPackage, tr: &RouteTransition) -> Option<EscalatorBank> {
    if tr.kind != ConnectorKind::Escalator {
        return None;
    }
    let (graph, levels) = (pkg.graph(), pkg.levels());
    let ours = graph.edge_index(*tr.edge_ids.first()?)?;
    let from = levels.canonical(tr.from_level);
    let canon = |node| levels.canonical(graph.node_level(node));
    // Our escalator's mouth on the departure floor and its far end.
    let ends = |edge: &knz_core::routing::graph::Edge| match (canon(edge.from) == from, canon(edge.to) == from) {
        (true, false) => Some((edge.from, edge.to)),
        (false, true) => Some((edge.to, edge.from)),
        _ => None,
    };
    let (entry, exit) = ends(graph.edge(ours))?;
    let to = canon(exit);
    let (p, q) = (graph.node_xyz(entry), graph.node_xyz(exit));
    let len = (q[0] - p[0]).hypot(q[1] - p[1]);
    if len < 0.5 {
        return None;
    }
    let u = [(q[0] - p[0]) / len, (q[1] - p[1]) / len];
    // Every connector edge carries an asset, so one asset is one escalator.
    let mut members: Vec<(u32, f32)> = vec![(graph.edge(ours).asset, 0.0)];
    for edge in graph.edges() {
        if edge.connector != Some(ConnectorKind::Escalator) || members.iter().any(|m| m.0 == edge.asset) {
            continue;
        }
        let Some((m_entry, m_exit)) = ends(edge) else { continue };
        if canon(m_exit) != to {
            continue;
        }
        let (a, b) = (graph.node_xyz(m_entry), graph.node_xyz(m_exit));
        let (along, lateral) = track_offset([p[0], p[1]], u, [a[0], a[1]]);
        let axis = (b[0] - a[0]).hypot(b[1] - a[1]);
        let parallel = axis >= 0.5 && ((b[0] - a[0]) * u[0] + (b[1] - a[1]) * u[1]).abs() >= BANK_PARALLEL_COS * axis;
        if parallel && along.hypot(lateral) <= BANK_RADIUS_M {
            members.push((edge.asset, lateral));
        }
    }
    if members.len() < 2 {
        return None;
    }
    // Leftmost first.
    let index = members.iter().filter(|m| m.1 > 0.0).count();
    Some(EscalatorBank { index: index.min(u8::MAX as usize) as u8, count: members.len().min(u8::MAX as usize) as u8 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relation_reads_at_after_and_t_junction_before() {
        let back = AFTER_M;
        // Right at the corner, either side, and just past it.
        assert_eq!(relation(0.0, 3.0, back), Some(Relation::At));
        assert_eq!(relation(-3.9, -5.9, back), Some(Relation::At));
        assert_eq!(relation(3.9, 2.0, back), Some(Relation::At));
        // Passed 4 to 10 m before the turn.
        assert_eq!(relation(-4.5, 2.0, back), Some(Relation::After));
        assert_eq!(relation(-10.0, -6.0, back), Some(Relation::After));
        // Directly ahead across a T-junction (4..6 m, |lateral| <= 2.5 m).
        assert_eq!(relation(4.5, 0.0, back), Some(Relation::Before));
        assert_eq!(relation(6.0, -2.5, back), Some(Relation::Before));
        // Too far off-axis for T-junction "before", or beyond BEFORE_M.
        assert_eq!(relation(4.5, 2.6, back), None);
        assert_eq!(relation(6.5, 0.0, back), None);
        assert_eq!(relation(20.0, 0.0, back), None);
        // Too far beside the path.
        assert_eq!(relation(0.0, 6.5, back), None);
        // Behind the traveller's back: outside the forward cone.
        assert_eq!(relation(-10.5, 0.0, back), None);
        assert_eq!(relation(-25.0, 1.0, back), None);
        // A short incoming leg limits "after" to the leg itself.
        assert_eq!(relation(-6.0, 1.0, 5.0), None);
        assert_eq!(relation(-4.5, 1.0, 5.0), Some(Relation::After));
        // Fresh off a lift: nothing behind the doors, not even "at".
        assert_eq!(relation(-2.0, 0.0, 0.0), None);
        assert_eq!(relation(-1.0, 3.0, 2.0), Some(Relation::At));
        assert_eq!(relation(-3.0, 3.0, 2.0), None);
        assert_eq!(relation(2.0, 0.0, 0.0), Some(Relation::At));
    }

    #[test]
    fn track_offset_is_left_positive() {
        // Heading north from the origin.
        let (along, lateral) = track_offset([0.0, 0.0], [0.0, 1.0], [-2.0, -5.0]);
        assert!((along + 5.0).abs() < 1e-6 && (lateral - 2.0).abs() < 1e-6, "west of a northbound path is left");
        let (_, lateral) = track_offset([0.0, 0.0], [1.0, 0.0], [3.0, -1.0]);
        assert!(lateral < 0.0, "south of an eastbound path is right");
    }
}
