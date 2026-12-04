//! Label anchors.
//!
//! ADR-02: Rust never shapes text. It answers *where* a label goes and
//! *whether it survives decluttering*; the platform (CoreText, Compose, the
//! DOM) draws the glyphs at the returned pixel. Anchors are projected through
//! the frame's camera, restricted to floors that are on show, gated by a
//! zoom-dependent tier, and thinned with a screen-space collision pass in
//! priority order.

use knz_core::package::poi::PoiIdx;
use knz_core::search::category::PoiCategory;

use crate::camera::CameraSnapshot;
use crate::math::Vec3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LabelKind {
    Poi(PoiIdx),
    /// The name tag of a floor slab (index into the scene's floors).
    Floor(usize),
}

/// Something that can carry a label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelSource {
    pub kind: LabelKind,
    /// World position in real metres (before floor explosion).
    pub position: Vec3,
    /// Index of the floor it belongs to.
    pub floor: usize,
    /// `0` = always shown, `1` = when zoomed in, `2` = only close up.
    pub tier: u8,
    /// Higher wins a collision within a tier.
    pub priority: f32,
}

/// Landmarks first, facilities next, tenants last.
pub fn tier_of(category: PoiCategory) -> u8 {
    use PoiCategory as C;
    match category {
        C::Exit | C::Gate | C::Platform | C::Elevator | C::Information => 0,
        C::Restroom
        | C::Ticketing
        | C::Escalator
        | C::Stairs
        | C::Locker
        | C::Atm
        | C::Bus
        | C::Taxi
        | C::FirstAid
        | C::Aed
        | C::NursingRoom
        | C::WaitingRoom => 1,
        C::Food | C::Shop | C::Room | C::Walkway | C::Other => 2,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelOptions {
    /// Collision box the platform reserves per label, in pixels, centred on the anchor.
    pub box_px: [f32; 2],
    /// Tier 1 appears below this many metres per pixel.
    pub tier1_max_mpp: f32,
    /// Tier 2 appears below this many metres per pixel.
    pub tier2_max_mpp: f32,
    /// Lift of the anchor above its floor, metres.
    pub lift_m: f32,
}

impl Default for LabelOptions {
    fn default() -> Self {
        Self { box_px: [112.0, 26.0], tier1_max_mpp: 0.45, tier2_max_mpp: 0.2, lift_m: 1.2 }
    }
}

/// A label's place on screen for one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LabelAnchor {
    pub kind: LabelKind,
    /// Pixels from the left edge.
    pub x: f32,
    /// Pixels from the top edge.
    pub y: f32,
    /// Normalised depth, for platform-side ordering.
    pub depth: f32,
    pub tier: u8,
    /// Draw it: on a shown floor, on screen, tier allowed, and not out-prioritised.
    pub visible: bool,
}

/// Uniform grid of accepted boxes for the collision pass.
struct Grid {
    cell: f32,
    cols: usize,
    rows: usize,
    cells: Vec<Vec<[f32; 4]>>,
}

impl Grid {
    fn new(viewport: [f32; 2], box_px: [f32; 2]) -> Self {
        let cell = box_px[0].max(box_px[1]).max(8.0);
        let cols = (viewport[0] / cell).ceil().max(1.0) as usize;
        let rows = (viewport[1] / cell).ceil().max(1.0) as usize;
        Self { cell, cols, rows, cells: vec![Vec::new(); cols * rows] }
    }

    fn span(&self, lo: f32, hi: f32, limit: usize) -> (usize, usize) {
        let a = (lo / self.cell).floor().clamp(0.0, (limit - 1) as f32) as usize;
        let b = (hi / self.cell).floor().clamp(0.0, (limit - 1) as f32) as usize;
        (a, b)
    }

    /// Inserts `rect` (`[x0, y0, x1, y1]`) unless it overlaps an accepted box.
    fn try_insert(&mut self, rect: [f32; 4]) -> bool {
        let (c0, c1) = self.span(rect[0], rect[2], self.cols);
        let (r0, r1) = self.span(rect[1], rect[3], self.rows);
        for r in r0..=r1 {
            for c in c0..=c1 {
                if self.cells[r * self.cols + c].iter().any(|o| rect[0] < o[2] && rect[2] > o[0] && rect[1] < o[3] && rect[3] > o[1]) {
                    return false;
                }
            }
        }
        for r in r0..=r1 {
            for c in c0..=c1 {
                self.cells[r * self.cols + c].push(rect);
            }
        }
        true
    }
}

/// Projects and declutters. `floor_state(floor)` returns `Some(y_offset)` —
/// the floor's world offset under the current explosion — when the floor is
/// on show, `None` when it is cut away or ghosted. The output is parallel to
/// `sources`.
pub fn project_labels(
    sources: &[LabelSource],
    camera: &CameraSnapshot,
    floor_state: impl Fn(usize) -> Option<f32>,
    options: &LabelOptions,
) -> Vec<LabelAnchor> {
    let mpp = camera.metres_per_pixel();
    let max_tier = if mpp <= options.tier2_max_mpp {
        2
    } else if mpp <= options.tier1_max_mpp {
        1
    } else {
        0
    };
    let [w, h] = camera.viewport;
    let mut anchors: Vec<LabelAnchor> = Vec::with_capacity(sources.len());
    let mut candidates: Vec<usize> = Vec::new();
    for (i, source) in sources.iter().enumerate() {
        let mut anchor = LabelAnchor { kind: source.kind, x: 0.0, y: 0.0, depth: 1.0, tier: source.tier, visible: false };
        if let Some(y_offset) = floor_state(source.floor) {
            let p = camera.project(source.position + Vec3 { x: 0.0, y: y_offset + options.lift_m, z: 0.0 });
            anchor.x = p.x;
            anchor.y = p.y;
            anchor.depth = p.depth;
            if source.tier <= max_tier && p.in_depth_range && p.x >= 0.0 && p.x <= w && p.y >= 0.0 && p.y <= h {
                candidates.push(i);
            }
        }
        anchors.push(anchor);
    }
    // Landmarks claim their space first; ties go to the authored priority, then to stable order.
    candidates.sort_by(|&a, &b| sources[a].tier.cmp(&sources[b].tier).then(sources[b].priority.total_cmp(&sources[a].priority)).then(a.cmp(&b)));
    let mut grid = Grid::new(camera.viewport, options.box_px);
    let (hw, hh) = (options.box_px[0] * 0.5, options.box_px[1] * 0.5);
    for i in candidates {
        let a = &mut anchors[i];
        a.visible = grid.try_insert([a.x - hw, a.y - hh, a.x + hw, a.y + hh]);
    }
    anchors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::Camera;
    use crate::math::vec3;

    fn camera(span: f32) -> CameraSnapshot {
        let mut camera = Camera::new(1000, 800);
        camera.fly_to(Some(0.0), Some(0.0), None, Some(span), None, None);
        camera.snap();
        camera.snapshot(1.0)
    }

    fn source(i: u32, x: f32, north: f32, floor: usize, tier: u8, priority: f32) -> LabelSource {
        LabelSource { kind: LabelKind::Poi(i), position: vec3(x, 0.0, -north), floor, tier, priority }
    }

    #[test]
    fn projects_to_pixels_and_hides_cut_away_floors() {
        // 80 m across 800 px: 10 px per metre.
        let cam = camera(80.0);
        let sources = [source(0, 10.0, 5.0, 0, 0, 1.0), source(1, -20.0, 0.0, 1, 0, 1.0)];
        let anchors = project_labels(&sources, &cam, |f| (f == 0).then_some(0.0), &LabelOptions::default());
        assert!(anchors[0].visible && (anchors[0].x - 600.0).abs() < 0.1 && (anchors[0].y - 350.0).abs() < 0.1, "{:?}", anchors[0]);
        assert!(!anchors[1].visible, "a label on a cut-away floor must not show");
    }

    #[test]
    fn collisions_resolve_by_tier_then_priority() {
        let cam = camera(80.0);
        let sources = [
            source(0, 0.0, 0.0, 0, 1, 9.0),
            // 2 m east = 20 px: overlaps the 112 px box. Lower tier number wins despite lower priority.
            source(1, 2.0, 0.0, 0, 0, 1.0),
            // Same tier as #0 but lower priority, overlapping #1 too.
            source(2, 4.0, 0.0, 0, 1, 3.0),
            // Far away: no conflict.
            source(3, 30.0, 20.0, 0, 1, 0.5),
        ];
        let options = LabelOptions { tier1_max_mpp: 1.0, ..LabelOptions::default() };
        let anchors = project_labels(&sources, &cam, |_| Some(0.0), &options);
        assert_eq!(anchors.iter().map(|a| a.visible).collect::<Vec<_>>(), vec![false, true, false, true]);
    }

    #[test]
    fn tiers_open_up_with_zoom() {
        let sources = [source(0, 0.0, 0.0, 0, 0, 1.0), source(1, 20.0, 10.0, 0, 1, 1.0), source(2, -20.0, -10.0, 0, 2, 1.0)];
        let visible =
            |span: f32| project_labels(&sources, &camera(span), |_| Some(0.0), &LabelOptions::default()).iter().map(|a| a.visible).collect::<Vec<_>>();
        assert_eq!(visible(600.0), vec![true, false, false]); // 0.75 m/px
        assert_eq!(visible(300.0), vec![true, true, false]); // 0.375 m/px
        assert_eq!(visible(120.0), vec![true, true, true]); // 0.15 m/px
    }

    #[test]
    fn off_screen_anchors_are_not_visible() {
        let cam = camera(80.0);
        let anchors = project_labels(&[source(0, 500.0, 0.0, 0, 0, 1.0)], &cam, |_| Some(0.0), &LabelOptions::default());
        assert!(!anchors[0].visible);
    }
}
