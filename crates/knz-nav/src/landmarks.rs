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

use knz_core::guidance::{GuidedRoute, Maneuver, RouteTransition};
use knz_core::package::l10n::{is_kanji_signage_ja, CompactL10n, Lang};
use knz_core::package::levels::LevelIdx;
use knz_core::package::manifest::Locale;
use knz_core::package::poi::{Poi, PoiIdx};
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::ConnectorKind;
use knz_core::search::category::PoiCategory;
use serde::Serialize;

/// A landmark this close to the turn vertex, along the path, is "at" it.
pub const AT_M: f32 = 4.0;
/// How far before the turn a landmark may stand and still read "after".
pub const AFTER_M: f32 = 10.0;
/// How far beside the incoming path a landmark may stand.
pub const LATERAL_M: f32 = 6.0;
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Relation {
    /// At the decision point.
    At,
    /// Passed shortly before the decision point.
    After,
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

/// One landmark (or none) per step of `route`.
pub fn select(pkg: &LoadedPackage, index: &LandmarkIndex, route: &GuidedRoute) -> Vec<Option<Landmark>> {
    (0..route.steps.len())
        .map(|i| {
            let step = &route.steps[i];
            let (a, z) = (step.point_range.0 as usize, step.point_range.1 as usize);
            let object = |category: Option<PoiCategory>, at: usize, radius: f32| object_anchor(pkg, index, route, category, at, radius);
            match step.maneuver {
                Maneuver::TurnLeft | Maneuver::TurnRight | Maneuver::SlightLeft | Maneuver::SlightRight | Maneuver::UTurn => turn_anchor(pkg, index, route, i),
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
    } else {
        None
    }
}

fn turn_anchor(pkg: &LoadedPackage, index: &LandmarkIndex, route: &GuidedRoute, i: usize) -> Option<Landmark> {
    let (level, v, u, back) = turn_frame(pkg, route, i)?;
    let reach = AFTER_M.hypot(LATERAL_M);
    let mut candidates: Vec<(PoiIdx, Relation, f32, bool, PoiCategory)> = Vec::new();
    for e in index.near(level, v, reach) {
        let (along, lateral) = track_offset(v, u, [e.x, e.y]);
        let Some(rel) = relation(along, lateral, back) else { continue };
        let poi = pkg.pois().get(e.poi);
        let Some(q) = quality(poi) else { continue };
        let dist = along.hypot(lateral);
        let score = q * (1.0 - dist / (2.0 * reach)) * if rel == Relation::After { 0.85 } else { 1.0 };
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
    fn relation_reads_at_and_after_and_never_before() {
        let back = AFTER_M;
        // Right at the corner, either side, and just past it.
        assert_eq!(relation(0.0, 3.0, back), Some(Relation::At));
        assert_eq!(relation(-3.9, -5.9, back), Some(Relation::At));
        assert_eq!(relation(3.9, 2.0, back), Some(Relation::At));
        // Passed 4 to 10 m before the turn.
        assert_eq!(relation(-4.5, 2.0, back), Some(Relation::After));
        assert_eq!(relation(-10.0, -6.0, back), Some(Relation::After));
        // Further down the old line than the turn: the traveller never reaches it.
        assert_eq!(relation(4.5, 0.0, back), None);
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
