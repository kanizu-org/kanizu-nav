//! `knz-scene` — the GPU-agnostic scene engine of Sta.Navi.
//!
//! Everything a station view needs that is *not* a draw call lives here, in
//! pure Rust with no `wgpu`, no windowing and no GPU types (ADR-03):
//!
//! | Module | Role |
//! |---|---|
//! | [`glb`] | Zero-copy GLB decoder (`KHR_mesh_quantization`, `EXT_meshopt_compression`, `IDX16`/`IDX32`, feature tables) → 20-byte vertices |
//! | [`meshopt`] | Pure-Rust `EXT_meshopt_compression` bitstream decoder (attributes, triangles, indices, filters) |
//! | [`circulation`] | v1.2 `circulation_spec.json` → stairs, escalators, ramps, multi-stop elevator shafts |
//! | [`props`] | v1.2 `instances.json` → per-`catalog_id` instance batches (`stanavi-props-v1`) |
//! | [`assets`] | Package → immutable [`SceneAssets`] (shared-`glb_path` dedup, per-floor context tracks) |
//! | [`nav_camera`] | Active-navigation camera director (look-ahead lead, exit-axis-up, one axis at a time), display-position glide, accuracy halo fade |
//! | [`camera`] | Eased orbit / tilt / pan / zoom (Kanizu's lens and timing), 2D ortho ↔ 3D perspective |
//! | [`scene`] | Floor cutaway / ghost / explode state machine → [`FrameSnapshot`] |
//! | [`theme`] | What the renderer colours by itself: backdrop, light, selection, route, the 2D plan palette (Kanizu's Sta.Navi) |
//! | [`plan`] | IMDF → flat 2D plan of a storey in Kanizu's look: streaming GeoJSON scan, ear clipping, hairline outlines, fare-zone tint |
//! | [`recede`] | Stepped stack recession of the storeys below the active one, mirrored from `mesh.wgsl` |
//! | [`route`] | Route ribbon mesh, sliced at the cutaway plane |
//! | [`pick`] | CPU BVH picking (no GPU readback) |
//! | [`labels`] | Label anchor projection and collision culling (glyphs stay native, ADR-02) |
//!
//! # The Plan B boundary
//!
//! A backend needs exactly three things from this crate:
//!
//! 1. [`SceneAssets`] — `IDX16` [`MeshChunk`](mesh::MeshChunk)s in one fixed
//!    20-byte vertex layout, uploaded once;
//! 2. a [`FrameSnapshot`] per frame — camera matrices, ready-made draw lists
//!    (opaque / ghost / glass / instanced props), the route
//!    ribbon and the highlight;
//! 3. nothing else: picking and label placement are answered here, on the CPU.
//!
//! `knz-render` implements that contract on `wgpu`. If ADR-03's kill gates
//! fail, a Metal or Filament backend implements the same contract and every
//! module in this crate is reused unchanged.
//!
//! World space is glTF's: right-handed, `+Y` up, metres, with the package
//! frame's `(east, north, up)` at `(x, y, -z)`.

#![forbid(unsafe_code)]

pub mod assets;
pub mod blend;
pub mod buildings;
mod bus_stops;
pub mod camera;
pub mod circulation;
pub mod connector_views;
pub mod error;
pub mod glb;
mod json_val;
pub mod label_text;
pub mod labels;
pub mod math;
pub mod mesh;
pub mod meshopt;
pub mod nav_camera;
pub mod outdoor_props;
pub mod palette;
pub mod pick;
pub mod pip;
pub mod plan;
pub mod props;
pub mod rail;
pub mod recede;
pub mod route;
pub mod scene;
pub mod theme;
pub mod thermal;
pub mod transition;
pub mod world;

#[cfg(feature = "testkit")]
pub mod testkit;

pub use assets::{Circulation3dDecoded, Context3dDecoded, Floor3dDecoded, Props3dDecoded, SceneAssets, SceneOptions};
pub use camera::{Camera, CameraSnapshot, ViewMode, Viewport};
pub use connector_views::{ConnectorEndpoint, ConnectorStop, ConnectorView, ConnectorViewKind, ConnectorViewSource, ConnectorViews};
pub use error::SceneError;
pub use palette::{Palette, PlanPalette};
pub use pick::PlanPick2d;
pub use pip::{
    PipCacheKey, PipConfig, PipFrame, PIP_DEFAULT_CORNER_RADIUS_PT, PIP_LOOKAHEAD_M, PIP_MAX_FPS, PIP_MAX_HEIGHT_PX, PIP_MAX_WIDTH_PX,
    PIP_MIN_REDRAW_INTERVAL_S, PIP_MIN_SIDE_PX, PIP_PROGRESS_STEP_M,
};
pub use plan::{build_level_plan, build_remaining_plans, build_storey_plan, FloorPlan, PlanLandingGhost, PlanSet, PlanStore};
pub use scene::{
    CutawayMode, DrawItem, FrameSnapshot, HaloFrame, LandingGhostFrame, LandingGhostState, LandingTransition, MarkerError, OffRouteTether, OutdoorPropDraw,
    PickOptions, PickResult, PositionAnchor, PositionHalo, Scene, UserPosition,
};
pub use theme::{ColorScheme, Theme};
pub use thermal::{ThermalTier, NATIVE_SCALE_CAP};
pub use transition::{InsetAnchors, InsetCamera, PassThroughRing, PipSpec, TransitionDirection, TransitionFloorReadiness, TransitionKey, TransitionPlan};
