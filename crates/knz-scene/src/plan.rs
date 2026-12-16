//! The 2D plan: a storey drawn flat from the package's IMDF, in Kanizu's look.
//!
//! In plan view a storey is not its 3D model seen from above but its IMDF
//! features painted as Kanizu paints them: flat fills by area, then 1 pt
//! hairlines, unlit (`crates/kanizu/src/map/paint.rs`, `style.rs`, `dev`).
//!
//! | Order | Feature | Fill | Outline |
//! |---|---|---|---|
//! | 0 | venue | `venue` | `venue_line` |
//! | 1 | building, footprint | `building` | `shell_line` |
//! | 2 | level | `level` | `shell_line` |
//! | 3 | section, facility | `section` | `area_line` |
//! | 4 | unit | its [`Area`] | `area_line` |
//! | 5 | fixture, kiosk | `fixture` | `shell_line` |
//! | 7 | detail | — | `detail_line` |
//! | 8 | opening | — | `opening_line` |
//!
//! Every fill is painted before every outline, each by order. A unit's area
//! comes from its category ([`Area::of`]); a walkway or platform whose
//! routing-graph nodes lie mostly in a paid fare zone is drawn paid
//! ([`UnitZones`]).
//!
//! Under the shell lies the outdoor background plan of a Kanizu `--ground`
//! export (`context/plan.geojson`): one fill per [`OutdoorSurfaceKind`] by
//! paint rank, decks over the street, hairlines only on decks, hatches and
//! neighbouring buildings. It shares the shell's buffers as an underlay
//! ([`FloorPlan::with_underlay`]) that is drawn whole before any other plan,
//! never joins bounds, slab masks or picking, and fades into the backdrop
//! off street level ([`CONTEXT_RECEDED_CLARITY`]).
//!
//! The GeoJSON is scanned, not parsed into a document ([`json`]): a scan
//! keeps the features of the levels it is asked for and skips the rest.
//! Polygons are triangulated by ear clipping ([`triangulate`]); outlines
//! are segments the renderer widens to a constant width on screen.

mod earcut;
pub mod json;

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use knz_core::geo::EnuProjector;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::{Graph, UNPAID_ZONE};

pub use earcut::triangulate;

use crate::assets::{FloorAsset, SceneAssets};
use crate::error::SceneError;
use crate::labels::{SlabHull, SlabMask};
use crate::math::{vec3, Aabb};
use crate::palette::{PlanPalette, Srgb};
use crate::theme::Theme;
use json::{parse_geometry, FeatureRef, FeatureStreamScanner, JsonError, Shape, ShapeKind};

/// What a unit is drawn as: the area-colour table's areas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Area {
    /// Outside the gates.
    Free,
    /// Inside the gates.
    Paid,
    /// A paid area inside the paid area: an express line's own gates.
    ExpressPaid,
    /// Shops, restrooms, ticket offices, clinics.
    Facilities,
    /// Waiting rooms, offices, lifts, back of house.
    Restricted,
    StairsEscalators,
    /// Roads and parking.
    Road,
    /// A category the table does not list.
    Other,
}

impl Area {
    pub const ALL: [Area; 8] = [Area::Free, Area::Paid, Area::ExpressPaid, Area::Facilities, Area::Restricted, Area::StairsEscalators, Area::Road, Area::Other];

    /// Explicit Kanizu `properties.kanizu_area` wire value → [`Area`].
    /// Accepts both the `.knznav` unit-area wire names (`free`, `paid`,
    /// `paid_shinkansen`, `facilities`, `restricted`, `circulation`, `other`)
    /// and theme-key spellings (`free_area`, `paid_area`, `express_paid`,
    /// `stairs_escalators`, `road`), ignoring ASCII case.
    pub fn from_kanizu_area(value: &str) -> Option<Area> {
        let lower = value.trim().to_ascii_lowercase();
        Some(match lower.as_str() {
            "free" | "free_area" => Area::Free,
            "paid" | "paid_area" => Area::Paid,
            "express_paid" | "paid_express" | "paid_shinkansen" | "paid_area_shinkansen" => Area::ExpressPaid,
            "facilities" => Area::Facilities,
            "restricted" => Area::Restricted,
            "circulation" | "stairs_escalators" => Area::StairsEscalators,
            "road" => Area::Road,
            "other" => Area::Other,
            _ => return None,
        })
    }

    /// The area of a unit category, by the part before its first `.` (so
    /// every `restroom.*` is a restroom), ignoring ASCII case. Kanizu's
    /// `Area::of`, `crates/kanizu/src/map/style.rs`.
    pub fn of(category: &str) -> Area {
        Area::listed(category).unwrap_or(Area::Other)
    }

    /// The area the table lists `category` under, or `None`.
    pub fn listed(category: &str) -> Option<Area> {
        let lower = category.trim().to_ascii_lowercase();
        let base = lower.split('.').next().unwrap_or(&lower);
        Some(match base {
            "walkway" | "ramp" | "footbridge" => Area::Free,
            "road" | "parking" => Area::Road,
            "platform" | "walkway_sta" | "ramp_sta" => Area::Paid,
            "restroom"
            | "accessible restroom"
            | "theater"
            | "retail"
            | "store"
            | "store_sta"
            | "publicfacility"
            | "tickets"
            | "ticket office"
            | "atm"
            | "clinic"
            | "pharmacy"
            | "information"
            | "firstaid"
            | "foodservice" => Area::Facilities,
            "elevator" | "auditorium" | "information desk" | "mothersroom" | "nonpublic" | "smokingarea" | "unenclosedarea" | "unspecified" | "waitingroom"
            | "office" | "room" => Area::Restricted,
            "stairs" | "escalator" | "movingwalkway" | "opentobelow" => Area::StairsEscalators,
            _ => return None,
        })
    }

    /// Circulation space: the areas a fare zone can turn paid.
    fn is_concourse(self) -> bool {
        matches!(self, Area::Free | Area::Paid)
    }
}

/// One colour of the plan: an index into [`ink_table`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Ink {
    Free,
    Paid,
    ExpressPaid,
    Facilities,
    Restricted,
    StairsEscalators,
    Road,
    Other,
    Venue,
    Building,
    Level,
    Section,
    Fixture,
    VenueLine,
    ShellLine,
    AreaLine,
    DetailLine,
    OpeningLine,
    ContextOpenParcel,
    ContextGreen,
    ContextWater,
    ContextCarriageway,
    ContextIntersection,
    ContextSharedRoad,
    ContextIsland,
    ContextSidewalk,
    ContextPlaza,
    ContextPedestrianDeck,
    ContextCrosswalk,
    ContextSubwayHatch,
    ContextRailCorridor,
    ContextNeighborBuilding,
    ContextDeckLine,
    ContextHatchLine,
    ContextBuildingLine,
}

/// Entries of [`ink_table`]: every [`Ink`], then unused room.
pub const INK_SLOTS: usize = 40;

/// How much of its colour the background plan keeps away from street level:
/// the rest blends into the backdrop, so a road never reads as a corridor.
pub const CONTEXT_RECEDED_CLARITY: f32 = 0.45;

impl Ink {
    pub const ALL: [Ink; 35] = [
        Ink::Free,
        Ink::Paid,
        Ink::ExpressPaid,
        Ink::Facilities,
        Ink::Restricted,
        Ink::StairsEscalators,
        Ink::Road,
        Ink::Other,
        Ink::Venue,
        Ink::Building,
        Ink::Level,
        Ink::Section,
        Ink::Fixture,
        Ink::VenueLine,
        Ink::ShellLine,
        Ink::AreaLine,
        Ink::DetailLine,
        Ink::OpeningLine,
        Ink::ContextOpenParcel,
        Ink::ContextGreen,
        Ink::ContextWater,
        Ink::ContextCarriageway,
        Ink::ContextIntersection,
        Ink::ContextSharedRoad,
        Ink::ContextIsland,
        Ink::ContextSidewalk,
        Ink::ContextPlaza,
        Ink::ContextPedestrianDeck,
        Ink::ContextCrosswalk,
        Ink::ContextSubwayHatch,
        Ink::ContextRailCorridor,
        Ink::ContextNeighborBuilding,
        Ink::ContextDeckLine,
        Ink::ContextHatchLine,
        Ink::ContextBuildingLine,
    ];

    /// An ink of the outdoor background plan.
    pub fn is_context(self) -> bool {
        self as usize >= Ink::ContextOpenParcel as usize
    }

    pub fn of_area(area: Area) -> Ink {
        match area {
            Area::Free => Ink::Free,
            Area::Paid => Ink::Paid,
            Area::ExpressPaid => Ink::ExpressPaid,
            Area::Facilities => Ink::Facilities,
            Area::Restricted => Ink::Restricted,
            Area::StairsEscalators => Ink::StairsEscalators,
            Area::Road => Ink::Road,
            Area::Other => Ink::Other,
        }
    }

    pub fn color(self, p: &PlanPalette) -> Srgb {
        match self {
            Ink::Free => p.free,
            Ink::Paid => p.paid,
            Ink::ExpressPaid => p.express_paid,
            Ink::Facilities => p.facilities,
            Ink::Restricted => p.restricted,
            Ink::StairsEscalators => p.stairs_escalators,
            Ink::Road => p.road,
            Ink::Other => p.other,
            Ink::Venue => p.venue,
            Ink::Building => p.building,
            Ink::Level => p.level,
            Ink::Section => p.section,
            Ink::Fixture => p.fixture,
            Ink::VenueLine => p.venue_line,
            Ink::ShellLine => p.shell_line,
            Ink::AreaLine => p.area_line,
            Ink::DetailLine => p.detail_line,
            Ink::OpeningLine => p.opening_line,
            Ink::ContextOpenParcel => p.context.open_parcel,
            Ink::ContextGreen => p.context.green,
            Ink::ContextWater => p.context.water,
            Ink::ContextCarriageway => p.context.carriageway,
            Ink::ContextIntersection => p.context.intersection,
            Ink::ContextSharedRoad => p.context.shared_road,
            Ink::ContextIsland => p.context.island,
            Ink::ContextSidewalk => p.context.sidewalk,
            Ink::ContextPlaza => p.context.plaza,
            Ink::ContextPedestrianDeck => p.context.pedestrian_deck,
            Ink::ContextCrosswalk => p.context.crosswalk,
            Ink::ContextSubwayHatch => p.context.subway_hatch,
            Ink::ContextRailCorridor => p.context.rail_corridor,
            Ink::ContextNeighborBuilding => p.context.neighbor_building,
            Ink::ContextDeckLine => p.context.deck_line,
            Ink::ContextHatchLine => p.context.hatch_line,
            Ink::ContextBuildingLine => p.context.building_line,
        }
    }
}

/// What one surface of the background plan is: Kanizu's `OutdoorSurfaceKind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutdoorSurfaceKind {
    OpenParcel,
    Green,
    Water,
    Carriageway,
    Intersection,
    SharedRoad,
    Island,
    Sidewalk,
    Plaza,
    Crosswalk,
    PedestrianDeck,
    SubwayHatch,
    RailCorridor,
    NeighborBuilding,
}

impl OutdoorSurfaceKind {
    pub const ALL: [OutdoorSurfaceKind; 14] = [
        Self::OpenParcel,
        Self::Green,
        Self::Water,
        Self::Carriageway,
        Self::Intersection,
        Self::SharedRoad,
        Self::Island,
        Self::Sidewalk,
        Self::Plaza,
        Self::Crosswalk,
        Self::PedestrianDeck,
        Self::SubwayHatch,
        Self::RailCorridor,
        Self::NeighborBuilding,
    ];

    /// The kind a `surface_kind` string names; `None` for one this reader predates.
    pub fn parse(kind: &str) -> Option<Self> {
        Some(match kind {
            "open_parcel" => Self::OpenParcel,
            "green" => Self::Green,
            "water" => Self::Water,
            "carriageway" => Self::Carriageway,
            "intersection" => Self::Intersection,
            "shared_road" => Self::SharedRoad,
            "island" => Self::Island,
            "sidewalk" => Self::Sidewalk,
            "plaza" => Self::Plaza,
            "crosswalk" => Self::Crosswalk,
            "pedestrian_deck" => Self::PedestrianDeck,
            "subway_hatch" => Self::SubwayHatch,
            "rail_corridor" => Self::RailCorridor,
            "neighbor_building" => Self::NeighborBuilding,
            _ => return None,
        })
    }

    /// Paint rank, bottom-up: parcels, green, water, roads, walking
    /// surfaces, markings and hatches, then neighbouring buildings.
    pub fn rank(self) -> usize {
        match self {
            Self::OpenParcel => 0,
            Self::Green => 1,
            Self::Water | Self::RailCorridor => 2,
            Self::Carriageway | Self::Intersection | Self::SharedRoad => 3,
            Self::Island | Self::Sidewalk | Self::Plaza | Self::PedestrianDeck => 4,
            Self::Crosswalk | Self::SubwayHatch => 5,
            Self::NeighborBuilding => 6,
        }
    }

    pub fn fill(self) -> Ink {
        match self {
            Self::OpenParcel => Ink::ContextOpenParcel,
            Self::Green => Ink::ContextGreen,
            Self::Water => Ink::ContextWater,
            Self::Carriageway => Ink::ContextCarriageway,
            Self::Intersection => Ink::ContextIntersection,
            Self::SharedRoad => Ink::ContextSharedRoad,
            Self::Island => Ink::ContextIsland,
            Self::Sidewalk => Ink::ContextSidewalk,
            Self::Plaza => Ink::ContextPlaza,
            Self::Crosswalk => Ink::ContextCrosswalk,
            Self::PedestrianDeck => Ink::ContextPedestrianDeck,
            Self::SubwayHatch => Ink::ContextSubwayHatch,
            Self::RailCorridor => Ink::ContextRailCorridor,
            Self::NeighborBuilding => Ink::ContextNeighborBuilding,
        }
    }

    /// The hairline the surface is edged with, if any.
    pub fn line(self) -> Option<Ink> {
        match self {
            Self::PedestrianDeck => Some(Ink::ContextDeckLine),
            Self::SubwayHatch => Some(Ink::ContextHatchLine),
            Self::NeighborBuilding => Some(Ink::ContextBuildingLine),
            _ => None,
        }
    }
}

/// Linear RGBA of every [`Ink`], indexed by `Ink as usize`: what the
/// renderer looks a plan vertex's colour up in.
pub fn ink_table(palette: &PlanPalette) -> [[f32; 4]; INK_SLOTS] {
    let mut table = [[0.0; 4]; INK_SLOTS];
    for ink in Ink::ALL {
        let [r, g, b] = ink.color(palette).linear();
        table[ink as usize] = [r, g, b, 1.0];
    }
    table
}

/// A plan vertex carries no unit: it is not part of one.
pub const NO_UNIT: u16 = u16::MAX;

/// One corner of a plan fill: 12 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct PlanVertex {
    /// World `(x, z)`: `(east, -north)` in metres.
    pub position: [f32; 2],
    pub ink: u16,
    /// Index into [`FloorPlan::units`], or [`NO_UNIT`].
    pub unit: u16,
}

pub const PLAN_VERTEX_STRIDE: usize = std::mem::size_of::<PlanVertex>();

/// One outline segment: 20 bytes. The renderer draws it as a quad of two
/// triangles, [`Theme::plan_outline_pt`](crate::Theme::plan_outline_pt)
/// wide on screen and lengthened by half that at each end so corners close.
#[derive(Debug, Clone, Copy, PartialEq, Pod, Zeroable)]
#[repr(C)]
pub struct PlanSegment {
    /// World `(x, z)` of each end.
    pub a: [f32; 2],
    pub b: [f32; 2],
    pub ink: u16,
    pub pad: u16,
}

pub const PLAN_SEGMENT_STRIDE: usize = std::mem::size_of::<PlanSegment>();

impl PlanVertex {
    pub fn as_bytes(vertices: &[Self]) -> &[u8] {
        bytemuck::cast_slice(vertices)
    }
}

impl PlanSegment {
    pub fn as_bytes(segments: &[Self]) -> &[u8] {
        bytemuck::cast_slice(segments)
    }
}

/// The flat geometry of one storey (or of the shell under every storey),
/// at `y = 0`: the renderer lifts it to the storey's slab.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FloorPlan {
    /// Fill corners, in paint order.
    pub vertices: Vec<PlanVertex>,
    /// Fill triangles, three per triangle, in paint order.
    pub indices: Vec<u32>,
    /// Outlines, in paint order, all after every fill.
    pub segments: Vec<PlanSegment>,
    /// Index in `segments` where fine detail (`ORDER_DETAIL` & `ORDER_OPENING`)
    /// segments begin. Zero-buffer 2D overview LOD: when `mpp > 0.35`, the
    /// renderer draws only `0..detail_segment_start`.
    pub detail_segment_start: u32,
    /// Ids of the units drawn, indexed by [`PlanVertex::unit`].
    pub units: Vec<Box<str>>,
    /// World bounds, `y = 0`.
    pub bounds: Aabb,
    /// Compact 8-point convex/oriented hull of this storey's plan footprint.
    pub slab_hull: SlabHull,
    /// Leading fill indices that are the outdoor background plan (the
    /// shell's underlay): drawn, fills then outlines, before any other plan.
    pub underlay_indices: u32,
    /// Leading outline segments that are the background plan's.
    pub underlay_segments: u32,
    /// `(vertices, indices, segments)` counts preserved when CPU vectors have
    /// been dropped via [`release_geometry`](Self::release_geometry).
    released: Option<(u32, u32, u32)>,
}

impl FloorPlan {
    pub fn is_empty(&self) -> bool {
        match self.released {
            Some((_, i, s)) => i == 0 && s == 0,
            None => self.indices.is_empty() && self.segments.is_empty(),
        }
    }

    /// True while the CPU vertex/index/segment buffers are still resident.
    pub fn has_geometry(&self) -> bool {
        self.released.is_none()
    }

    pub fn triangle_count(&self) -> usize {
        let (i, s) = match self.released {
            Some((_, i, s)) => (i as usize, s as usize),
            None => (self.indices.len(), self.segments.len()),
        };
        i / 3 + 2 * s
    }

    /// Bytes a renderer uploads: fill vertices, fill indices and segments.
    pub fn gpu_bytes(&self) -> usize {
        let (v, i, s) = match self.released {
            Some((v, i, s)) => (v as usize, i as usize, s as usize),
            None => (self.vertices.len(), self.indices.len(), self.segments.len()),
        };
        v * PLAN_VERTEX_STRIDE + i * 4 + s * PLAN_SEGMENT_STRIDE
    }

    /// Drops the CPU fill/outline vectors while keeping `units`, `bounds`,
    /// `detail_segment_start`, and buffer counts so metadata queries still work.
    pub fn release_geometry(&mut self) {
        if self.released.is_some() {
            return;
        }
        self.released = Some((self.vertices.len() as u32, self.indices.len() as u32, self.segments.len() as u32));
        self.vertices = Vec::new();
        self.indices = Vec::new();
        self.segments = Vec::new();
    }

    /// Lightweight metadata-only copy with empty CPU geometry vectors (for
    /// keeping inside `SceneAssets` while a per-map [`PlanStore`] consumes the
    /// live geometry buffers on GPU upload).
    pub fn meta_only(&self) -> Self {
        let counts = self.released.unwrap_or((self.vertices.len() as u32, self.indices.len() as u32, self.segments.len() as u32));
        let slab_hull = if self.slab_hull.is_valid() { self.slab_hull } else { self.slab_hull() };
        Self {
            vertices: Vec::new(),
            indices: Vec::new(),
            segments: Vec::new(),
            detail_segment_start: self.detail_segment_start,
            units: self.units.clone(),
            bounds: self.bounds,
            slab_hull,
            underlay_indices: self.underlay_indices,
            underlay_segments: self.underlay_segments,
            released: Some(counts),
        }
    }

    /// True when the plan carries a background underlay.
    pub fn has_underlay(&self) -> bool {
        self.underlay_indices > 0 || self.underlay_segments > 0
    }

    /// Puts `underlay` (the outdoor background plan) under this plan in one
    /// set of buffers. Bounds, hull and units stay this plan's own, so
    /// framing, slab masks and picking never see the surrounding streets.
    pub fn with_underlay(self, underlay: FloorPlan) -> FloorPlan {
        if underlay.indices.is_empty() && underlay.segments.is_empty() {
            return self;
        }
        let (underlay_indices, underlay_segments) = (underlay.indices.len() as u32, underlay.segments.len() as u32);
        FloorPlan { underlay_indices, underlay_segments, ..stack(underlay, self) }
    }

    /// Rasterises this plan's unit fill triangles (excluding the building
    /// footprint / shell polygons with `NO_UNIT`) into a [`SlabMask`] so Stage 0
    /// label occlusion works before 3D GLBs arrive.
    pub fn slab_mask(&self) -> SlabMask {
        if self.indices.is_empty() || self.vertices.is_empty() {
            return SlabMask::default();
        }
        let mut bounds = Aabb::EMPTY;
        for v in &self.vertices {
            if v.unit != NO_UNIT {
                bounds.grow(vec3(v.position[0], 0.0, v.position[1]));
            }
        }
        if bounds.is_empty() {
            return SlabMask::default();
        }
        let mut mask = SlabMask::new(&bounds);
        for t in self.indices.chunks_exact(3) {
            let (Some(a), Some(b), Some(c)) = (self.vertices.get(t[0] as usize), self.vertices.get(t[1] as usize), self.vertices.get(t[2] as usize)) else {
                continue;
            };
            if a.unit == NO_UNIT || b.unit == NO_UNIT || c.unit == NO_UNIT {
                continue;
            }
            mask.add_triangle(vec3(a.position[0], 0.0, a.position[1]), vec3(b.position[0], 0.0, b.position[1]), vec3(c.position[0], 0.0, c.position[1]));
        }
        mask
    }

    /// Extracts the compact 8-point [`SlabHull`] of this storey's plan
    /// footprint (units when present, else all fill vertices) for Stage 0/1
    /// zoom-sliding 3D floor tags.
    pub fn slab_hull(&self) -> SlabHull {
        let mut hull = SlabHull::from_points_xz(self.vertices.iter().filter(|v| v.unit != NO_UNIT).map(|v| v.position));
        if !hull.is_valid() {
            hull = SlabHull::from_points_xz(self.vertices.iter().map(|v| v.position));
        }
        if !hull.is_valid() {
            hull = SlabHull::from_aabb(&self.bounds);
        }
        hull
    }

    pub fn index_bytes(&self) -> &[u8] {
        bytemuck::cast_slice(&self.indices)
    }

    /// The plan's index of unit `unit_id`, as its vertices carry it.
    pub fn unit_index(&self, unit_id: &str) -> Option<u16> {
        self.units.iter().position(|u| &**u == unit_id).map(|i| i as u16)
    }

    /// FNV-1a over the geometry (positions to the centimetre), for pinning
    /// what a package builds.
    pub fn geometry_hash(&self) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        let mut eat = |bytes: &[u8]| {
            for &b in bytes {
                h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
            }
        };
        // Positions to the centimetre, so the last bit of a float never moves it.
        let cm = |x: f32| ((x * 100.0).round() as i32).to_le_bytes();
        for v in &self.vertices {
            v.position.iter().for_each(|&c| eat(&cm(c)));
            eat(&v.ink.to_le_bytes());
            eat(&v.unit.to_le_bytes());
        }
        eat(self.index_bytes());
        for s in &self.segments {
            s.a.iter().chain(&s.b).for_each(|&c| eat(&cm(c)));
            eat(&s.ink.to_le_bytes());
        }
        for unit in &self.units {
            eat(unit.as_bytes());
        }
        h
    }
}

/// `over` painted after `under` in one set of buffers, keeping `over`'s
/// bounds, hull and units; `over`'s detail tail stays the tail.
fn stack(under: FloorPlan, over: FloorPlan) -> FloorPlan {
    let base = under.vertices.len() as u32;
    let under_segments = under.segments.len() as u32;
    let mut vertices = under.vertices;
    vertices.extend(over.vertices);
    let mut indices = under.indices;
    indices.extend(over.indices.iter().map(|&i| base + i));
    let mut segments = under.segments;
    segments.extend(over.segments);
    FloorPlan { vertices, indices, segments, detail_segment_start: over.detail_segment_start + under_segments, ..over }
}

/// What one frame draws of the plans: the storeys drawn flat, in plan view
/// (or pending storeys falling back to their 2D plan in early 3D).
#[derive(Debug, Clone, PartialEq)]
pub struct PlanFrame {
    /// World `y` the [shell](PlanSet::shell) is drawn at: the active storey's.
    pub shell_y: f32,
    /// Whether to draw the plan shell (`true` in 2D plan view; `false` for
    /// 3D early-fallback pending floors).
    pub draw_shell: bool,
    /// The storeys drawn from their plans, bottom-up. Their meshes, the
    /// circulation and the props are not drawn.
    pub floors: Vec<PlanDraw>,
    /// Linear RGBA of every [`Ink`] in this frame's theme.
    pub inks: [[f32; 4]; INK_SLOTS],
    /// Width of every outline, in logical points.
    pub outline_pt: f32,
    /// Opacity of the 2D plan (`1.0` in pure 2D; `0 < alpha < 1` during
    /// mid-tilt cross-fade rendered via `plan_prepass` + `Equal` `plan_color`).
    pub alpha: f32,
    /// How much of its colour the outdoor background plan keeps: `1` with
    /// the street-level storey active, [`CONTEXT_RECEDED_CLARITY`] above or
    /// below it. Already folded into the context entries of [`inks`](Self::inks).
    pub context_clarity: f32,
    /// Optional localized destination-floor 2D onion-skin ghost (`PR-NAV-LandingGhost`).
    pub landing_ghost: Option<PlanLandingGhost>,
}

/// Destination-floor 2D onion-skin ghost parameters on [`PlanFrame`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanLandingGhost {
    /// Index into [`PlanSet::floors`].
    pub floor: usize,
    /// Base opacity (`~0.30..=0.32 * strength`), radially masked `18 -> 26 m` in `plan.wgsl`.
    pub opacity: f32,
    /// True when descending (`to_floor_y < active_floor_y`): draws underneath the active 2D floor.
    pub going_down: bool,
}

impl Default for PlanFrame {
    fn default() -> Self {
        Self {
            shell_y: 0.0,
            draw_shell: false,
            floors: Vec::new(),
            inks: [[0.0; 4]; INK_SLOTS],
            outline_pt: 0.0,
            alpha: 0.0,
            context_clarity: 1.0,
            landing_ghost: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlanDraw {
    /// Index into [`PlanSet::floors`].
    pub floor: usize,
    /// World `y` of the storey's slab.
    pub y: f32,
    /// The unit drawn selected, as [`PlanVertex::unit`] numbers it, or [`NO_UNIT`].
    pub highlight_unit: u16,
}

impl PlanFrame {
    /// Populates `self` for a scene, reusing `self.floors` capacity so
    /// steady-state 2D frames do not allocate. Returns `false` when no storey
    /// matched `shown` with a plan.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn fill(
        &mut self,
        assets: &SceneAssets,
        theme: &Theme,
        shown: impl Fn(usize) -> bool,
        y_of: impl Fn(usize) -> f32,
        selected: Option<(usize, u32)>,
        active: usize,
        draw_shell: bool,
        alpha: f32,
    ) -> bool {
        self.floors.clear();
        for floor in 0..assets.floors.len() {
            if !shown(floor) {
                continue;
            }
            let Some(plan) = assets.plans.floor(floor) else { continue };
            let highlight_unit = selected
                .filter(|&(f, _)| f == floor)
                .and_then(|(_, feature)| assets.floors[floor].features.id(feature))
                .and_then(|id| plan.unit_index(id))
                .unwrap_or(NO_UNIT);
            self.floors.push(PlanDraw { floor, y: y_of(floor), highlight_unit });
        }
        if self.floors.is_empty() {
            return false;
        }
        self.shell_y = y_of(active);
        self.draw_shell = draw_shell;
        self.context_clarity = if assets.street_floor() == Some(active) { 1.0 } else { CONTEXT_RECEDED_CLARITY };
        self.inks = ink_table(&theme.plan);
        recede_context_inks(&mut self.inks, theme.backdrop, self.context_clarity);
        self.outline_pt = theme.plan_outline_pt;
        self.alpha = alpha.clamp(0.0, 1.0);
        self.landing_ghost = None;
        true
    }
}

/// Blends the background plan's inks towards the backdrop, keeping `clarity`
/// of each: an opaque fill that reads as a faded one, with no blending.
fn recede_context_inks(inks: &mut [[f32; 4]; INK_SLOTS], backdrop: [f32; 3], clarity: f32) {
    if clarity >= 1.0 {
        return;
    }
    for ink in Ink::ALL.into_iter().filter(|ink| ink.is_context()) {
        let c = &mut inks[ink as usize];
        for i in 0..3 {
            c[i] = backdrop[i] + (c[i] - backdrop[i]) * clarity;
        }
    }
}

/// Per-map CPU plan buffer store consumed on GPU upload so CPU plan vectors are
/// never retained inside shared `Arc<SceneAssets>`, while preserving clean
/// rebuild from the package after device loss.
#[derive(Debug, Clone, Default)]
pub struct PlanStore {
    pub floors: Vec<Option<FloorPlan>>,
    pub shell: Option<FloorPlan>,
}

impl PlanStore {
    pub fn new(floor_count: usize) -> Self {
        Self { floors: vec![None; floor_count], shell: None }
    }

    pub fn take_floor(&mut self, floor: usize) -> Option<FloorPlan> {
        self.floors.get_mut(floor).and_then(Option::take)
    }

    pub fn take_shell(&mut self) -> Option<FloorPlan> {
        self.shell.take()
    }
}

/// The plans of a package's storeys.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanSet {
    /// Parallel to [`SceneAssets::floors`](crate::SceneAssets::floors); an
    /// empty plan where the package has no IMDF for the storey.
    pub floors: Vec<FloorPlan>,
    /// What lies under every storey: the venue, and the buildings and
    /// footprints that are not tied to one storey.
    pub shell: FloorPlan,
}

impl PlanSet {
    /// The plan of storey `floor`, if the package draws it.
    pub fn floor(&self, floor: usize) -> Option<&FloorPlan> {
        self.floors.get(floor).filter(|p| !p.is_empty())
    }

    pub fn is_empty(&self) -> bool {
        self.floors.iter().all(FloorPlan::is_empty)
    }

    /// Builds the plan of every storey in `floors` (each the union of its
    /// member levels) in one scan of each IMDF file. A package without
    /// IMDF builds an empty set.
    pub fn from_package(pkg: &LoadedPackage, floors: &[FloorAsset]) -> Result<Self, SceneError> {
        let levels = pkg.levels();
        let mut slots = HashMap::new();
        let mut ordinals = HashMap::new();
        for (f, floor) in floors.iter().enumerate() {
            for &level in &floor.levels {
                let level = levels.get(level);
                slots.insert(level.level_id.as_str(), (f, level.z_m));
            }
            ordinals.entry(floor.ordinal).or_insert_with(Vec::new).push(f);
        }
        let mut builders: Vec<Builder> = floors.iter().map(|_| Builder::default()).collect();
        let mut shell = Builder::default();
        let mut scan = Scan::new(pkg);
        scan.levels(&mut |id| slots.get(id).copied(), &mut builders)?;
        scan.shell(
            &mut shell,
            |ordinal| match ordinal {
                Some(o) => ordinals.get(&(o as i32)).map_or(&[][..], |f| &f[..]),
                None => &[],
            },
            &mut builders,
        )?;
        let floors: Vec<FloorPlan> = builders.into_iter().map(Builder::finish).collect();
        // A storey with neither a level polygon nor a unit is not drawn from IMDF.
        let floors = floors.into_iter().map(|p| if p.indices.is_empty() { FloorPlan::default() } else { p }).collect();
        let underlay = scan.context_underlay();
        Ok(Self { floors, shell: shell.finish().with_underlay(underlay) })
    }
}

/// The plan of the one level `level_id`: its level polygon, units,
/// sections, fixtures, details and openings, without the shell. The scan
/// keeps that level's features and skips every other level's. An unknown
/// level, or a package without IMDF, builds an empty plan.
pub fn build_level_plan(pkg: &LoadedPackage, level_id: &str) -> Result<FloorPlan, SceneError> {
    let Some(level) = pkg.levels().index_of(level_id) else { return Ok(FloorPlan::default()) };
    let z = pkg.levels().get(level).z_m;
    let mut builders = [Builder::default()];
    Scan::new(pkg).levels(&mut |id| (id == level_id).then_some((0, z)), &mut builders)?;
    let [builder] = builders;
    Ok(builder.finish())
}

/// Builds the complete 2D plan of one multi-level storey (`floor.levels`, plus
/// any footprints carrying `floor.ordinal`), and optionally the station shell
/// (`venue`, `building`, non-ordinal `footprint`) in one streaming IMDF pass.
pub fn build_storey_plan(pkg: &LoadedPackage, floor: &FloorAsset, include_shell: bool) -> Result<(FloorPlan, Option<FloorPlan>), SceneError> {
    let levels = pkg.levels();
    let mut slots = HashMap::with_capacity(floor.levels.len());
    for &level in &floor.levels {
        let level = levels.get(level);
        slots.insert(level.level_id.as_str(), (0usize, level.z_m));
    }
    let mut builders = [Builder::default()];
    let mut shell = Builder::default();
    let mut scan = Scan::new(pkg);
    scan.levels(&mut |id| slots.get(id).copied(), &mut builders)?;
    let floor_slice = [0usize];
    let target_ordinal = floor.ordinal;
    if include_shell {
        scan.shell(&mut shell, |ordinal| if ordinal == Some(f64::from(target_ordinal)) { &floor_slice[..] } else { &[] }, &mut builders)?;
    } else {
        // Still attach footprints matching this storey's ordinal without keeping shell geometry.
        let mut discard = Builder::default();
        scan.shell_footprints_only(|ordinal| if ordinal == Some(f64::from(target_ordinal)) { &floor_slice[..] } else { &[] }, &mut builders, &mut discard)?;
    }
    let underlay = if include_shell { scan.context_underlay() } else { FloorPlan::default() };
    let [builder] = builders;
    let plan = builder.finish();
    let plan = if plan.indices.is_empty() { FloorPlan::default() } else { plan };
    Ok((plan, include_shell.then(|| shell.finish().with_underlay(underlay))))
}

/// Builds the 2D plans of every storey in `floors` except `skip_floor` in a
/// single streaming IMDF pass (Stage 1).
pub fn build_remaining_plans(pkg: &LoadedPackage, floors: &[FloorAsset], skip_floor: Option<usize>) -> Result<Vec<(usize, FloorPlan)>, SceneError> {
    let target_floors: Vec<usize> = (0..floors.len()).filter(|&f| Some(f) != skip_floor).collect();
    if target_floors.is_empty() {
        return Ok(Vec::new());
    }
    let levels = pkg.levels();
    let mut slots = HashMap::new();
    let mut ordinals: HashMap<i32, Vec<usize>> = HashMap::new();
    for (local, &f) in target_floors.iter().enumerate() {
        let floor = &floors[f];
        for &level in &floor.levels {
            let level = levels.get(level);
            slots.insert(level.level_id.as_str(), (local, level.z_m));
        }
        ordinals.entry(floor.ordinal).or_default().push(local);
    }
    let mut builders: Vec<Builder> = target_floors.iter().map(|_| Builder::default()).collect();
    let mut scan = Scan::new(pkg);
    scan.levels(&mut |id| slots.get(id).copied(), &mut builders)?;
    let mut discard = Builder::default();
    scan.shell_footprints_only(
        |ordinal| match ordinal {
            Some(o) => ordinals.get(&(o as i32)).map_or(&[][..], |v| &v[..]),
            None => &[],
        },
        &mut builders,
        &mut discard,
    )?;
    let out = target_floors
        .into_iter()
        .zip(builders)
        .map(|(f, b)| {
            let plan = b.finish();
            (f, if plan.indices.is_empty() { FloorPlan::default() } else { plan })
        })
        .collect();
    Ok(out)
}

/// The fare-zone area of every unit the routing graph walks through.
///
/// A unit whose graph nodes lie mostly in paid fare zones is paid: express
/// paid when most of those are zones named `express…` (any case), paid
/// otherwise. A package with no fare zones, a unit no node names, and a
/// unit mostly outside the gates keep the area of their category, so a zone
/// only ever turns a concourse paid.
#[derive(Debug, Clone, Default)]
pub struct UnitZones {
    paid: HashMap<Box<str>, Area>,
}

impl UnitZones {
    pub fn from_graph(graph: &Graph) -> Self {
        let zones = graph.zones();
        if zones.len() <= 1 {
            return Self::default();
        }
        let express: Vec<bool> = zones.iter().map(|z| z.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("express"))).collect();
        let nodes = (0..graph.node_count() as u32).filter_map(|n| {
            let zone = graph.node_zone(n);
            let kind = if zone == UNPAID_ZONE {
                Area::Free
            } else if express[zone as usize] {
                Area::ExpressPaid
            } else {
                Area::Paid
            };
            Some((graph.node_unit_id(n)?, kind))
        });
        Self::from_nodes(nodes)
    }

    /// From `(unit id, zone area of one of its nodes)` pairs.
    pub fn from_nodes<'a>(nodes: impl Iterator<Item = (&'a str, Area)>) -> Self {
        let mut counts: HashMap<&str, [u32; 3]> = HashMap::new();
        for (unit, area) in nodes {
            let slot = match area {
                Area::Paid => 1,
                Area::ExpressPaid => 2,
                _ => 0,
            };
            counts.entry(unit).or_default()[slot] += 1;
        }
        let paid = counts
            .into_iter()
            .filter_map(|(unit, [free, paid, express])| {
                let area = if free > paid + express {
                    return None;
                } else if express > paid {
                    Area::ExpressPaid
                } else {
                    Area::Paid
                };
                Some((Box::from(unit), area))
            })
            .collect();
        Self { paid }
    }

    /// The area a unit of `category` is drawn as.
    pub fn area(&self, unit_id: Option<&str>, category: &str) -> Area {
        let area = Area::of(category);
        match unit_id.and_then(|id| self.paid.get(id)) {
            Some(&zone) if area.is_concourse() => zone,
            _ => area,
        }
    }

    /// The area a unit is drawn as, preferring an explicit `kanizu_area`
    /// classification before falling back to [`area`](Self::area).
    pub fn area_with_override(&self, unit_id: Option<&str>, category: &str, kanizu_area: Option<&str>) -> Area {
        if let Some(explicit) = kanizu_area.and_then(Area::from_kanizu_area) {
            return explicit;
        }
        self.area(unit_id, category)
    }

    pub fn is_empty(&self) -> bool {
        self.paid.is_empty()
    }
}

/// Paint orders, as Kanizu's style table numbers them.
const ORDERS: usize = 9;
const ORDER_VENUE: usize = 0;
const ORDER_BUILDING: usize = 1;
const ORDER_LEVEL: usize = 2;
const ORDER_SECTION: usize = 3;
const ORDER_UNIT: usize = 4;
const ORDER_FIXTURE: usize = 5;
const ORDER_DETAIL: usize = 7;
const ORDER_OPENING: usize = 8;

/// One plan under construction: fills and outlines bucketed by paint order.
#[derive(Default)]
struct Builder {
    fills: [(Vec<PlanVertex>, Vec<u32>); ORDERS],
    lines: [Vec<PlanSegment>; ORDERS],
    units: Vec<Box<str>>,
    /// Scratch: one polygon's projected rings and its triangles.
    ring: Vec<[f64; 2]>,
    starts: Vec<usize>,
    triangles: Vec<u32>,
}

/// How one kind of feature is painted.
#[derive(Clone, Copy)]
struct Paint {
    order: usize,
    fill: Option<Ink>,
    line: Option<Ink>,
}

impl Builder {
    /// Adds `shape` projected through `project`, which maps `[lon, lat]` to world `(x, z)`.
    fn add(&mut self, shape: &Shape, paint: Paint, unit: u16, project: &dyn Fn([f64; 2]) -> [f64; 2]) {
        let order = paint.order;
        match shape.kind {
            ShapeKind::None => {}
            ShapeKind::Lines => {
                for k in 0..shape.parts.len() {
                    let points: Vec<[f64; 2]> = shape.part(k).iter().map(|&p| project(p)).collect();
                    let Some(line) = paint.line else { continue };
                    for pair in points.windows(2) {
                        segment(&mut self.lines[order], pair[0], pair[1], line, order);
                    }
                }
            }
            ShapeKind::Polygons => {
                for polygon in 0..shape.polygons.len() {
                    self.ring.clear();
                    self.starts.clear();
                    for part in shape.polygon(polygon) {
                        let points = shape.part(part);
                        // GeoJSON closes a ring by repeating its first point.
                        let open = match points {
                            [first, .., last] if first == last => &points[..points.len() - 1],
                            _ => points,
                        };
                        if open.is_empty() {
                            // Without its outline a polygon has nothing to hold its holes.
                            if part == shape.polygon(polygon).start {
                                break;
                            }
                            continue;
                        }
                        let start = self.ring.len();
                        self.starts.push(start);
                        self.ring.extend(open.iter().map(|&p| project(p)));
                        let ring = &self.ring[start..];
                        if let Some(line) = paint.line {
                            for (k, &a) in ring.iter().enumerate() {
                                segment(&mut self.lines[order], a, ring[(k + 1) % ring.len()], line, order);
                            }
                        }
                    }
                    let Some(ink) = paint.fill else { continue };
                    self.triangles.clear();
                    triangulate(&self.ring, &self.starts, &mut self.triangles);
                    if self.triangles.is_empty() {
                        continue;
                    }
                    let (vertices, indices) = &mut self.fills[order];
                    let base = vertices.len() as u32;
                    vertices.extend(self.ring.iter().map(|p| PlanVertex { position: [p[0] as f32, p[1] as f32], ink: ink as u16, unit }));
                    indices.extend(self.triangles.iter().map(|&i| base + i));
                }
            }
        }
    }

    /// The index the next unit's vertices carry.
    fn unit(&mut self, id: Option<&str>) -> u16 {
        match id {
            Some(id) if self.units.len() < usize::from(NO_UNIT) => {
                self.units.push(Box::from(id));
                (self.units.len() - 1) as u16
            }
            _ => NO_UNIT,
        }
    }

    fn finish(self) -> FloorPlan {
        let mut plan = FloorPlan { units: self.units, bounds: Aabb::EMPTY, ..FloorPlan::default() };
        for (vertices, indices) in self.fills {
            let base = plan.vertices.len() as u32;
            plan.indices.extend(indices.into_iter().map(|i| base + i));
            plan.vertices.extend(vertices);
        }
        // `self.lines` is bucketed in paint order `0..ORDERS`; orders 0..ORDER_DETAIL
        // are structural/area outlines, while ORDER_DETAIL (7) and ORDER_OPENING (8)
        // form the contiguous fine-detail tail skipped at zoomed-out overview LOD.
        plan.detail_segment_start = self.lines[..ORDER_DETAIL].iter().map(Vec::len).sum::<usize>() as u32;
        plan.segments = self.lines.into_iter().flatten().collect();
        let corners = plan.vertices.iter().map(|v| v.position).chain(plan.segments.iter().flat_map(|s| [s.a, s.b]));
        for [x, z] in corners {
            plan.bounds.grow(vec3(x, 0.0, z));
        }
        plan.slab_hull = plan.slab_hull();
        plan
    }
}

fn segment(out: &mut Vec<PlanSegment>, a: [f64; 2], b: [f64; 2], ink: Ink, order: usize) {
    if a != b {
        out.push(PlanSegment { a: [a[0] as f32, a[1] as f32], b: [b[0] as f32, b[1] as f32], ink: ink as u16, pad: order as u16 });
    }
}

/// Which builder a level's features go to, and the level's elevation.
type LevelSlot<'s> = dyn FnMut(&str) -> Option<(usize, f64)> + 's;

/// Which property names a feature's level.
#[derive(Clone, Copy)]
enum LevelKey {
    /// The feature's own `id` (a level).
    Id,
    LevelId,
}

/// Stream optional IMDF detail linework without constructing a second floor plan.
pub(crate) fn for_each_detail(pkg: &LoadedPackage, visit: impl FnMut(FeatureRef<'_>) -> Result<(), SceneError>) -> Result<bool, SceneError> {
    Scan::new(pkg).stream_file("detail", visit)
}

/// Reads a package's IMDF files, one at a time.
struct Scan<'p> {
    pkg: &'p LoadedPackage,
    projector: EnuProjector,
    dir: String,
    shape: Shape,
}

impl From<JsonError> for SceneError {
    fn from(e: JsonError) -> Self {
        SceneError::Schema { entry: String::new(), message: e.to_string() }
    }
}

impl SceneError {
    /// A schema error of a scan, filed under the entry scanned.
    fn in_entry(self, entry: &str) -> Self {
        match self {
            SceneError::Schema { message, .. } => SceneError::schema(entry, message),
            other => other,
        }
    }
}

impl<'p> Scan<'p> {
    fn new(pkg: &'p LoadedPackage) -> Self {
        let manifest = pkg.manifest();
        let dir = manifest.entries.imdf_manifest.as_deref().and_then(|m| m.rsplit_once('/')).map_or("imdf", |(dir, _)| dir).to_owned();
        Self { pkg, projector: *pkg.projector(), dir, shape: Shape::default() }
    }

    /// Streams `imdf/<name>.geojson` through [`FeatureStreamScanner`] using the
    /// package's bounded 64 KiB DEFLATE reader, returning `Ok(false)` when the
    /// file is absent.
    fn stream_file(&self, name: &str, mut on_feature: impl FnMut(FeatureRef<'_>) -> Result<(), SceneError>) -> Result<bool, SceneError> {
        let path = format!("{}/{name}.geojson", self.dir);
        if self.pkg.archive().get(&path).is_none() {
            return Ok(false);
        }
        let mut scanner = FeatureStreamScanner::new();
        self.pkg.stream_text_entry(&path, |chunk| scanner.feed(chunk, &mut on_feature)).map_err(|e| e.in_entry(&path))?;
        scanner.finish().map_err(|e| SceneError::from(e).in_entry(&path))?;
        Ok(true)
    }

    /// Projects `[lon, lat]` at elevation `z` to world `(x, z)`.
    fn projection(projector: EnuProjector, z: f64) -> impl Fn([f64; 2]) -> [f64; 2] {
        move |[lon, lat]| {
            let [east, north, _] = projector.to_enu(lon, lat, z);
            [east, -north]
        }
    }

    /// Scans `name`, adding each feature whose level `slot` maps to a builder.
    fn level_file(
        &mut self,
        name: &str,
        key: LevelKey,
        paint: impl Fn(&FeatureRef<'_>, &UnitZones) -> Paint,
        slot: &mut LevelSlot<'_>,
        builders: &mut [Builder],
    ) -> Result<(), SceneError> {
        let path = format!("{}/{name}.geojson", self.dir);
        if self.pkg.archive().get(&path).is_none() {
            return Ok(());
        }
        let units = name == "unit";
        let zones = if units { UnitZones::from_graph(self.pkg.graph()) } else { UnitZones::default() };
        let (projector, shape) = (self.projector, &mut self.shape);
        let mut scanner = FeatureStreamScanner::new();
        self.pkg
            .stream_text_entry(&path, |chunk| {
                scanner.feed(chunk, |feature| -> Result<(), SceneError> {
                    let level = match key {
                        LevelKey::Id => feature.id.as_deref(),
                        LevelKey::LevelId => feature.level_id.as_deref(),
                    };
                    let (Some((target, z)), Some(geometry)) = (level.and_then(&mut *slot), feature.geometry) else { return Ok(()) };
                    parse_geometry(geometry, shape)?;
                    let builder = &mut builders[target];
                    let unit = if units { builder.unit(feature.id.as_deref()) } else { NO_UNIT };
                    builder.add(shape, paint(&feature, &zones), unit, &Self::projection(projector, z));
                    Ok(())
                })
            })
            .map_err(|e| e.in_entry(&path))?;
        scanner.finish().map_err(|e| SceneError::from(e).in_entry(&path))
    }

    /// Every per-level layer, into the builders `slot` names.
    fn levels(&mut self, slot: &mut LevelSlot<'_>, builders: &mut [Builder]) -> Result<(), SceneError> {
        let fixed = |order, fill, line| move |_: &FeatureRef<'_>, _: &UnitZones| Paint { order, fill, line: Some(line) };
        // A level is its own feature: its id is the level id.
        self.level_file("level", LevelKey::Id, fixed(ORDER_LEVEL, Some(Ink::Level), Ink::ShellLine), slot, builders)?;
        for name in ["section", "facility"] {
            self.level_file(name, LevelKey::LevelId, fixed(ORDER_SECTION, Some(Ink::Section), Ink::AreaLine), slot, builders)?;
        }
        let unit = |f: &FeatureRef<'_>, zones: &UnitZones| Paint {
            order: ORDER_UNIT,
            fill: Some(Ink::of_area(zones.area_with_override(f.id.as_deref(), f.category.as_deref().unwrap_or(""), f.kanizu_area.as_deref()))),
            line: Some(Ink::AreaLine),
        };
        self.level_file("unit", LevelKey::LevelId, unit, slot, builders)?;
        for name in ["fixture", "kiosk"] {
            self.level_file(name, LevelKey::LevelId, fixed(ORDER_FIXTURE, Some(Ink::Fixture), Ink::ShellLine), slot, builders)?;
        }
        self.level_file("detail", LevelKey::LevelId, fixed(ORDER_DETAIL, None, Ink::DetailLine), slot, builders)?;
        self.level_file("opening", LevelKey::LevelId, fixed(ORDER_OPENING, None, Ink::OpeningLine), slot, builders)
    }

    /// The venue, buildings and footprints. A footprint that names its
    /// `ordinal` goes to the storeys of that ordinal; everything else to the shell.
    fn shell<'o>(&mut self, shell: &mut Builder, storeys: impl Fn(Option<f64>) -> &'o [usize], floors: &mut [Builder]) -> Result<(), SceneError> {
        let z = self.pkg.manifest().anchor.elev_m;
        for (name, paint) in [
            ("venue", Paint { order: ORDER_VENUE, fill: Some(Ink::Venue), line: Some(Ink::VenueLine) }),
            ("building", Paint { order: ORDER_BUILDING, fill: Some(Ink::Building), line: Some(Ink::ShellLine) }),
            ("footprint", Paint { order: ORDER_BUILDING, fill: Some(Ink::Building), line: Some(Ink::ShellLine) }),
        ] {
            let project = Self::projection(self.projector, z);
            let mut shape = std::mem::take(&mut self.shape);
            let result = self.stream_file(name, |feature| -> Result<(), SceneError> {
                let Some(geometry) = feature.geometry else { return Ok(()) };
                parse_geometry(geometry, &mut shape)?;
                let targets = if name == "footprint" { storeys(feature.ordinal) } else { &[] };
                if targets.is_empty() && (name != "footprint" || feature.ordinal.is_none()) {
                    shell.add(&shape, paint, NO_UNIT, &project);
                }
                for &f in targets {
                    floors[f].add(&shape, paint, NO_UNIT, &project);
                }
                Ok(())
            });
            self.shape = shape;
            result?;
        }
        Ok(())
    }

    /// The outdoor background plan (`context/plan.geojson`): every polygon
    /// surface by paint rank, street level first and decks (`ordinal >= 1`)
    /// over it. A kind this reader predates, a line or a point is skipped,
    /// and a file that cannot be read costs the background, never the plan.
    fn context_underlay(&mut self) -> FloorPlan {
        let Some(path) = self.pkg.context_plan_path() else { return FloorPlan::default() };
        let project = Self::projection(self.projector, self.pkg.manifest().anchor.elev_m);
        let (mut street, mut decks) = (Builder::default(), Builder::default());
        let mut shape = std::mem::take(&mut self.shape);
        let mut scanner = FeatureStreamScanner::new();
        let read = self.pkg.stream_text_entry(path, |chunk| {
            scanner.feed(chunk, |feature| -> Result<(), SceneError> {
                let (Some(kind), Some(geometry)) = (feature.kind.as_deref().and_then(OutdoorSurfaceKind::parse), feature.geometry) else { return Ok(()) };
                parse_geometry(geometry, &mut shape)?;
                if shape.kind != ShapeKind::Polygons {
                    return Ok(());
                }
                let builder = if feature.ordinal.is_some_and(|o| o >= 1.0) { &mut decks } else { &mut street };
                builder.add(&shape, Paint { order: kind.rank(), fill: Some(kind.fill()), line: kind.line() }, NO_UNIT, &project);
                Ok(())
            })
        });
        self.shape = shape;
        if read.is_err() || scanner.finish().is_err() {
            return FloorPlan::default();
        }
        stack(street.finish(), decks.finish())
    }

    /// Scans only `footprint.geojson` to attach ordinal-specific footprints to
    /// `floors` without re-scanning `venue` / `building` (Stage 1).
    fn shell_footprints_only<'o>(
        &mut self,
        storeys: impl Fn(Option<f64>) -> &'o [usize],
        floors: &mut [Builder],
        _discard: &mut Builder,
    ) -> Result<(), SceneError> {
        let z = self.pkg.manifest().anchor.elev_m;
        let paint = Paint { order: ORDER_BUILDING, fill: Some(Ink::Building), line: Some(Ink::ShellLine) };
        let project = Self::projection(self.projector, z);
        let mut shape = std::mem::take(&mut self.shape);
        let result = self.stream_file("footprint", |feature| -> Result<(), SceneError> {
            let targets = storeys(feature.ordinal);
            if targets.is_empty() {
                return Ok(());
            }
            let Some(geometry) = feature.geometry else { return Ok(()) };
            parse_geometry(geometry, &mut shape)?;
            for &f in targets {
                floors[f].add(&shape, paint, NO_UNIT, &project);
            }
            Ok(())
        });
        self.shape = shape;
        result?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_polygon_with_an_empty_outline_draws_nothing_not_its_hole() {
        let mut shape = Shape::default();
        parse_geometry(br#"{"type":"Polygon","coordinates":[[],[[1,1],[2,1],[2,2],[1,2],[1,1]]]}"#, &mut shape).expect("parses");
        let mut builder = Builder::default();
        builder.add(&shape, Paint { order: ORDER_UNIT, fill: Some(Ink::Level), line: Some(Ink::AreaLine) }, NO_UNIT, &|p| p);
        assert!(builder.lines.iter().all(Vec::is_empty));
        assert!(builder.fills.iter().all(|(v, i)| v.is_empty() && i.is_empty()));
    }

    #[test]
    fn categories_map_to_kanizu_areas() {
        assert_eq!(Area::of("walkway"), Area::Free);
        assert_eq!(Area::of("Platform"), Area::Paid);
        assert_eq!(Area::of("restroom.female"), Area::Facilities);
        assert_eq!(Area::of(" room "), Area::Restricted);
        assert_eq!(Area::of("escalator"), Area::StairsEscalators);
        assert_eq!(Area::of("parking"), Area::Road);
        assert_eq!(Area::of("vegetation"), Area::Other);
        assert_eq!(Area::listed("vegetation"), None);
    }

    #[test]
    fn every_ink_has_its_own_slot_in_both_palettes() {
        assert!(Ink::ALL.len() <= INK_SLOTS);
        for (k, ink) in Ink::ALL.iter().enumerate() {
            assert_eq!(*ink as usize, k);
        }
        let light = ink_table(&PlanPalette::LIGHT);
        let dark = ink_table(&PlanPalette::DARK);
        assert_eq!(light[Ink::AreaLine as usize][..3], Srgb(0x657678).linear());
        assert_eq!(dark[Ink::AreaLine as usize][..3], Srgb(0x7f8c88).linear());
        assert_eq!(light[Ink::ExpressPaid as usize][..3], Srgb(0xe5eff7).linear());
        assert_eq!(dark[Ink::ExpressPaid as usize][..3], Srgb(0x212d36).linear());
        assert_eq!(light[Ink::Free as usize], [1.0; 4]);
        assert!(light.iter().zip(&dark).skip(Ink::ALL.len()).all(|(a, b)| *a == [0.0; 4] && *b == [0.0; 4]));
    }

    #[test]
    fn zones_turn_a_concourse_paid_and_leave_everything_else_alone() {
        let nodes = [
            ("concourse", Area::Free),
            ("concourse", Area::Free),
            ("inside", Area::Paid),
            ("inside", Area::Paid),
            ("inside", Area::Free),
            ("express", Area::ExpressPaid),
            ("express", Area::ExpressPaid),
            ("express", Area::Paid),
            ("shop", Area::Paid),
            ("edge", Area::Free),
            ("edge", Area::Paid),
        ];
        let zones = UnitZones::from_nodes(nodes.into_iter());
        assert_eq!(zones.area(Some("concourse"), "walkway"), Area::Free);
        assert_eq!(zones.area(Some("inside"), "walkway"), Area::Paid);
        assert_eq!(zones.area(Some("express"), "platform"), Area::ExpressPaid);
        // A tie sits on the gate line: paid.
        assert_eq!(zones.area(Some("edge"), "ramp"), Area::Paid);
        // Only concourses take a zone's colour; a shop inside the gates stays a facility.
        assert_eq!(zones.area(Some("shop"), "retail"), Area::Facilities);
        // A zone never turns a paid platform free, and an unzoned unit keeps its category.
        assert_eq!(zones.area(Some("concourse"), "platform"), Area::Paid);
        assert_eq!(zones.area(Some("nowhere"), "walkway"), Area::Free);
        assert_eq!(zones.area(None, "platform"), Area::Paid);
        assert!(UnitZones::from_nodes(std::iter::empty()).is_empty());

        // Explicit `kanizu_area` takes precedence over category and graph-zone heuristics.
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("paid")), Area::Paid);
        assert_eq!(zones.area_with_override(Some("inside"), "walkway", Some("free")), Area::Free);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("express_paid")), Area::ExpressPaid);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("paid_shinkansen")), Area::ExpressPaid);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("circulation")), Area::StairsEscalators);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("facilities")), Area::Facilities);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("restricted")), Area::Restricted);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("road")), Area::Road);
        assert_eq!(zones.area_with_override(Some("concourse"), "walkway", Some("other")), Area::Other);
        // Unknown or absent `kanizu_area` preserves exact category + zone fallback.
        assert_eq!(zones.area_with_override(Some("inside"), "walkway", Some("unknown_future_area")), Area::Paid);
        assert_eq!(zones.area_with_override(Some("inside"), "walkway", None), Area::Paid);
    }
}
