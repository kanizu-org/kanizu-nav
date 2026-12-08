//! Stylized outdoor streetscape props (`context/props.json`).
//!
//! Parses `context/props.json` with a compact manual [`serde_json::Value`] pass
//! (avoiding serde derive bloat) into one [`OutdoorPropBatch`] per
//! [`OutdoorPropKind`], sharing the existing 32-byte [`InstanceRaw`] GPU layout
//! (`vs_prop` + `fs_lit`).
//!
//! Procedural meshes are authored in unit proportions (`radius = 1`, `height = 1`,
//! origin on the street at `y = 0`, `+X` forward) and scaled per-instance by
//! `[radius_m, height_m, radius_m]`. Vertex `feature[0]` carries an outdoor
//! material role (`OUTDOOR_ROLE_*`) so `mesh.wgsl` adapts Light ↔ Dark mode
//! reactively on the GPU without rebuilding static geometry.

use std::f32::consts::TAU;

use serde_json::Value;

use crate::error::SceneError;
use crate::math::{vec3, Aabb, Vec3};
use crate::mesh::{MaterialClass, MeshChunk, TriSoup};
use crate::palette::Srgb;
use crate::props::InstanceRaw;

/// Hard safety cap on outdoor prop instances loaded from a single package.
pub const MAX_OUTDOOR_PROPS: usize = 8_192;

/// Reject absurd coordinates (metres from anchor) to guard bounds and precision.
const MAX_COORD_ABS_M: f32 = 50_000.0;

/// Outdoor material role encoded in `Vertex::feature[0]` (read by `mesh.wgsl`
/// when `draw.params.z < -12.0`).
pub const OUTDOOR_ROLE_ARCH: u16 = 0;
pub const OUTDOOR_ROLE_FOLIAGE: u16 = 1;
pub const OUTDOOR_ROLE_LAMP_GLOW: u16 = 2;
pub const OUTDOOR_ROLE_SIGNAL_LENS: u16 = 3;
pub const OUTDOOR_ROLE_LAMP_POOL: u16 = 4;

/// Index in [`OutdoorPropCatalog::meshes`] of the soft warm-gold Dark-mode
/// street lamp ground glow pool disc (drawn with `StreetLamp` instances).
pub const LAMP_GLOW_POOL_SLOT: usize = OutdoorPropKind::ALL.len();

macro_rules! outdoor_kinds {
    ($($variant:ident => ($name:literal, $def_h:expr, $def_r:expr)),+ $(,)?) => {
        /// Recognized outdoor streetscape prop kinds from `context/props.json`.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum OutdoorPropKind { $($variant),+ }

        impl OutdoorPropKind {
            pub const ALL: [Self; 10] = [$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }

            pub fn parse(kind: &str) -> Option<Self> {
                match kind { $($name => Some(Self::$variant),)+ _ => None }
            }

            /// Fallback `(height_m, radius_m)` when omitted by the bundle.
            pub fn default_dimensions(self) -> (f32, f32) {
                match self { $(Self::$variant => ($def_h, $def_r)),+ }
            }
        }
    };
}

outdoor_kinds! {
    StreetLamp => ("street_lamp", 6.0, 0.6),
    StreetTreeBroadleaf => ("street_tree_broadleaf", 6.0, 2.1),
    StreetTreeConifer => ("street_tree_conifer", 7.0, 1.8),
    ShrubBed => ("shrub_bed", 0.9, 1.8),
    TrafficSignal => ("traffic_signal", 4.5, 0.8),
    BusShelter => ("bus_shelter", 2.8, 2.2),
    Statue => ("statue", 1.8, 1.0),
    Bench => ("bench", 0.8, 0.9),
    Bollard => ("bollard", 0.9, 0.18),
    Kiosk => ("kiosk", 2.6, 1.5),
}

/// One outdoor prop placement in glTF Y-up world space (explode factor 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OutdoorPropInstance {
    pub position: Vec3,
    /// Counter-clockwise about `+Y`, `0` facing `+X` (east).
    pub yaw_rad: f32,
    /// `[radius_m, height_m, radius_m]` scaling the unit procedural mesh.
    pub scale: [f32; 3],
    /// World `y` of the street-level storey so floor explosion lifts outdoor
    /// props in lockstep with `context_ground`.
    pub street_y: f32,
}

/// All placements of one [`OutdoorPropKind`].
#[derive(Debug, Clone)]
pub struct OutdoorPropBatch {
    pub kind: OutdoorPropKind,
    pub instances: Vec<OutdoorPropInstance>,
    /// World-space bounds at explode factor 1 (conservative across scale & yaw).
    pub bounds: Aabb,
}

impl OutdoorPropBatch {
    pub fn raw(&self) -> Vec<InstanceRaw> {
        self.instances
            .iter()
            .map(|i| [i.position.x, i.position.y, i.position.z, i.yaw_rad, i.scale[0], i.scale[1], i.scale[2], i.street_y])
            .collect()
    }
}

/// Parsed outdoor streetscape props, batched by [`OutdoorPropKind`].
#[derive(Debug, Clone, Default)]
pub struct OutdoorProps {
    /// At most one batch per kind, in [`OutdoorPropKind`] enum order.
    pub batches: Vec<OutdoorPropBatch>,
}

impl OutdoorProps {
    pub fn is_empty(&self) -> bool {
        self.batches.is_empty()
    }

    pub fn instance_count(&self) -> usize {
        self.batches.iter().map(|b| b.instances.len()).sum()
    }

    /// Parses `context/props.json` with a manual [`serde_json::Value`] walk.
    ///
    /// - Accepts `schema_version` as integer `1`, float `1.0`, or string `"1"` / `"1.*"`.
    /// - Converts `pos = [east_m, north_m, up_m]` from local Z-up ENU to glTF Y-up `(east, up, -north)`.
    /// - Silently skips unknown `kind` strings (forward-compatible) and malformed/non-finite entries.
    /// - Caps accepted props at [`MAX_OUTDOOR_PROPS`].
    pub fn parse(entry: &str, bytes: &[u8], street_y: f32) -> Result<Self, SceneError> {
        let doc: Value = serde_json::from_slice(bytes).map_err(|e| SceneError::schema(entry, e.to_string()))?;
        let Some(obj) = doc.as_object() else {
            return Err(SceneError::schema(entry, "root must be a JSON object"));
        };
        if let Some(ver) = obj.get("schema_version") {
            let valid = match ver {
                Value::Number(n) => n.as_u64() == Some(1) || n.as_f64().is_some_and(|v| (v - 1.0).abs() < 1e-6),
                Value::String(s) => s == "1" || s.strip_prefix("1.").is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())),
                _ => false,
            };
            if !valid {
                return Err(SceneError::schema(entry, format!("schema_version: unsupported {ver}")));
            }
        }
        let Some(items) = obj.get("props") else {
            return Ok(Self::default());
        };
        let Some(items) = items.as_array() else {
            return Err(SceneError::schema(entry, "props: expected an array"));
        };

        let mut grouped: [Vec<OutdoorPropInstance>; OutdoorPropKind::ALL.len()] = Default::default();
        let mut accepted = 0usize;

        for item in items {
            if accepted >= MAX_OUTDOOR_PROPS {
                break;
            }
            let Some(map) = item.as_object() else { continue };
            let Some(kind) = map.get("kind").and_then(Value::as_str).and_then(OutdoorPropKind::parse) else {
                continue;
            };
            let Some(pos) = map.get("pos").and_then(Value::as_array) else { continue };
            if pos.len() != 3 {
                continue;
            }
            let (Some(east), Some(north), Some(up)) = (finite_f32(&pos[0]), finite_f32(&pos[1]), finite_f32(&pos[2])) else {
                continue;
            };
            if east.abs() > MAX_COORD_ABS_M || north.abs() > MAX_COORD_ABS_M || up.abs() > MAX_COORD_ABS_M {
                continue;
            }
            let yaw_rad = match map.get("yaw_rad") {
                None | Some(Value::Null) => 0.0,
                Some(v) => match finite_f32(v) {
                    Some(y) => y,
                    None => continue,
                },
            };
            let (def_h, def_r) = kind.default_dimensions();
            let height_m = match map.get("height_m") {
                None | Some(Value::Null) => def_h,
                Some(v) => match finite_f32(v).filter(|&h| h > 0.0) {
                    Some(h) => h.clamp(0.15, 30.0),
                    None => continue,
                },
            };
            let radius_m = match map.get("radius_m") {
                None | Some(Value::Null) => def_r,
                Some(v) => match finite_f32(v).filter(|&r| r > 0.0) {
                    Some(r) => r.clamp(0.08, 15.0),
                    None => continue,
                },
            };

            let position = vec3(east, up, -north);
            grouped[kind as usize].push(OutdoorPropInstance { position, yaw_rad, scale: [radius_m, height_m, radius_m], street_y });
            accepted += 1;
        }

        let mut batches = Vec::new();
        for (idx, instances) in grouped.into_iter().enumerate() {
            if instances.is_empty() {
                continue;
            }
            let kind = OutdoorPropKind::ALL[idx];
            // Generous horizontal pad for cantilevered lamp arms / glow pools.
            let horiz_mult = match kind {
                OutdoorPropKind::StreetLamp => 8.5,
                OutdoorPropKind::TrafficSignal => 2.5,
                _ => 1.5,
            };
            let mut bounds = Aabb::EMPTY;
            for i in &instances {
                let hr = i.scale[0] * horiz_mult;
                let h = i.scale[1] * 1.1;
                bounds.grow(vec3(i.position.x - hr, i.position.y - 0.1, i.position.z - hr));
                bounds.grow(vec3(i.position.x + hr, i.position.y + h, i.position.z + hr));
            }
            batches.push(OutdoorPropBatch { kind, instances, bounds });
        }
        Ok(Self { batches })
    }
}

fn finite_f32(v: &Value) -> Option<f32> {
    let x = v.as_f64()? as f32;
    x.is_finite().then_some(x)
}

/// Bundled stylized procedural meshes for outdoor streetscape props.
///
/// Indices `0..OutdoorPropKind::ALL.len()` hold each kind's opaque mesh; index
/// [`LAMP_GLOW_POOL_SLOT`] holds the alpha-blended warm-gold Dark-mode ground
/// glow pool disc shared by `StreetLamp` instances.
#[derive(Debug, Clone)]
pub struct OutdoorPropCatalog {
    pub meshes: Vec<MeshChunk>,
}

impl OutdoorPropCatalog {
    pub fn mesh(&self, kind: OutdoorPropKind) -> &MeshChunk {
        &self.meshes[kind as usize]
    }

    pub fn lamp_glow_pool(&self) -> &MeshChunk {
        &self.meshes[LAMP_GLOW_POOL_SLOT]
    }

    /// Builds the 10 stylized Apple Maps outdoor meshes plus the lamp glow pool.
    pub fn stylized() -> Self {
        let mut meshes: Vec<MeshChunk> = OutdoorPropKind::ALL
            .iter()
            .map(|&kind| {
                let mut chunks = build_kind(kind).into_chunks();
                debug_assert_eq!(chunks.len(), 1);
                chunks.pop().unwrap_or_default()
            })
            .collect();
        let mut pool = build_lamp_glow_pool().into_chunks();
        debug_assert_eq!(pool.len(), 1);
        meshes.push(pool.pop().unwrap_or_default());
        Self { meshes }
    }
}

// ── Procedural geometry helpers ──────────────────────────────────────────────

#[inline]
fn srgb(hex: u32) -> [u8; 4] {
    Srgb(hex).vertex()
}

#[allow(clippy::too_many_arguments)]
fn box_part(s: &mut TriSoup, cx: f32, cz: f32, y0: f32, size: [f32; 3], side: [u8; 4], top: [u8; 4], class: MaterialClass) {
    let (hx, hz) = (size[0] * 0.5, size[2] * 0.5);
    s.aabb(vec3(cx - hx, y0, cz - hz), vec3(cx + hx, y0 + size[1], cz + hz), side, top, class);
}

/// Tapered vertical cylinder / frustum / cone with outward-facing flat facets.
#[allow(clippy::too_many_arguments)]
fn tapered_prism(
    s: &mut TriSoup,
    cx: f32,
    cz: f32,
    y0: f32,
    y1: f32,
    r0: f32,
    r1: f32,
    sides: usize,
    rot: f32,
    side_col: [u8; 4],
    top_col: [u8; 4],
    class: MaterialClass,
) {
    let pt = |i: usize, r: f32, y: f32| {
        let a = rot + (i as f32 / sides as f32) * TAU;
        let (sin, cos) = a.sin_cos();
        vec3(cx + cos * r, y, cz + sin * r)
    };
    let top_c = vec3(cx, y1, cz);
    let bot_c = vec3(cx, y0, cz);
    for i in 0..sides {
        let j = (i + 1) % sides;
        let (a0, b0) = (pt(i, r0, y0), pt(j, r0, y0));
        let (a1, b1) = (pt(i, r1, y1), pt(j, r1, y1));
        let mid_dir = vec3((a0.x + b0.x) * 0.5 - cx, (r0 - r1).max(0.0) * 0.2, (a0.z + b0.z) * 0.5 - cz);
        if r1 > 1e-4 {
            s.quad_facing(a0, b0, b1, a1, mid_dir, side_col, class);
            // Top cap facing +Y.
            if (b1 - top_c).cross(a1 - top_c).y >= 0.0 {
                s.tri(top_c, b1, a1, top_col, class);
            } else {
                s.tri(top_c, a1, b1, top_col, class);
            }
        } else {
            let n = (b0 - a0).cross(top_c - a0);
            if n.dot(mid_dir) >= 0.0 {
                s.tri(a0, b0, top_c, side_col, class);
            } else {
                s.tri(b0, a0, top_c, side_col, class);
            }
        }
        // Bottom cap facing -Y.
        if r0 > 1e-4 {
            if (a0 - bot_c).cross(b0 - bot_c).y <= 0.0 {
                s.tri(bot_c, a0, b0, side_col, class);
            } else {
                s.tri(bot_c, b0, a0, side_col, class);
            }
        }
    }
}

/// Sculpted low-poly faceted botanical crown / cushion with vertical tonal lift.
#[allow(clippy::too_many_arguments)]
fn faceted_crown(
    s: &mut TriSoup,
    center: Vec3,
    radii: [f32; 3],
    sides: usize,
    rings: usize,
    col_bot: [u8; 4],
    col_mid: [u8; 4],
    col_top: [u8; 4],
    class: MaterialClass,
) {
    let ring_pt = |r: usize, i: usize| -> Vec3 {
        let phi = -std::f32::consts::FRAC_PI_2 + (r as f32 / rings as f32) * std::f32::consts::PI;
        let theta = (i as f32 / sides as f32) * TAU + (r as f32) * 0.27;
        let (sp, cp) = phi.sin_cos();
        let (st, ct) = theta.sin_cos();
        vec3(center.x + radii[0] * cp * ct, center.y + radii[1] * sp, center.z + radii[2] * cp * st)
    };
    let bot = vec3(center.x, center.y - radii[1], center.z);
    let top = vec3(center.x, center.y + radii[1], center.z);
    let tri_out = |s: &mut TriSoup, a: Vec3, b: Vec3, c: Vec3, col: [u8; 4]| {
        let out = (a + b + c) * (1.0 / 3.0) - center;
        if (b - a).cross(c - a).dot(out) >= 0.0 {
            s.tri(a, b, c, col, class);
        } else {
            s.tri(a, c, b, col, class);
        }
    };
    for i in 0..sides {
        let j = (i + 1) % sides;
        tri_out(s, bot, ring_pt(1, j), ring_pt(1, i), col_bot);
        tri_out(s, top, ring_pt(rings - 1, i), ring_pt(rings - 1, j), col_top);
    }
    for r in 1..(rings - 1) {
        let col = if r * 2 >= rings { col_top } else { col_mid };
        for i in 0..sides {
            let j = (i + 1) % sides;
            let (a, b, c, d) = (ring_pt(r, i), ring_pt(r, j), ring_pt(r + 1, j), ring_pt(r + 1, i));
            tri_out(s, a, b, c, col);
            tri_out(s, a, c, d, col);
        }
    }
}

fn build_kind(kind: OutdoorPropKind) -> TriSoup {
    use MaterialClass::{Matte, Metal};
    let mut s = TriSoup::new();
    match kind {
        OutdoorPropKind::StreetTreeBroadleaf => {
            // Slender tapered warm-bark trunk.
            s.feature = OUTDOOR_ROLE_ARCH;
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.46, 0.115, 0.072, 6, 0.0, srgb(0x837568), srgb(0x75675b), Matte);
            // Multi-lobed stylized faceted Apple Maps foliage crown.
            s.feature = OUTDOOR_ROLE_FOLIAGE;
            let (bot, mid, top) = (srgb(0x5d825a), srgb(0x74996d), srgb(0x90b485));
            faceted_crown(&mut s, vec3(0.0, 0.68, 0.0), [0.88, 0.32, 0.84], 8, 4, bot, mid, top, Matte);
            faceted_crown(&mut s, vec3(0.36, 0.57, 0.22), [0.54, 0.23, 0.52], 7, 3, bot, mid, top, Matte);
            faceted_crown(&mut s, vec3(-0.32, 0.60, -0.24), [0.52, 0.22, 0.50], 7, 3, bot, mid, top, Matte);
        }
        OutdoorPropKind::StreetTreeConifer => {
            s.feature = OUTDOOR_ROLE_ARCH;
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.30, 0.12, 0.08, 6, 0.0, srgb(0x7b6d60), srgb(0x706256), Matte);
            s.feature = OUTDOOR_ROLE_FOLIAGE;
            tapered_prism(&mut s, 0.0, 0.0, 0.22, 0.58, 0.98, 0.20, 8, 0.0, srgb(0x4e7953), srgb(0x5d8a60), Matte);
            tapered_prism(&mut s, 0.0, 0.0, 0.48, 0.82, 0.74, 0.14, 8, 0.39, srgb(0x5b895f), srgb(0x6c9c6d), Matte);
            tapered_prism(&mut s, 0.0, 0.0, 0.72, 1.00, 0.46, 0.0, 8, 0.19, srgb(0x6e9e70), srgb(0x7fb07d), Matte);
        }
        OutdoorPropKind::ShrubBed => {
            // Low architectural limestone planter curb.
            s.feature = OUTDOOR_ROLE_ARCH;
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.36, 1.00, 0.96, 8, 0.39, srgb(0xc8c2b7), srgb(0xd8d3c9), Matte);
            // Soft clustered botanical hedge cushion.
            s.feature = OUTDOOR_ROLE_FOLIAGE;
            let (bot, mid, top) = (srgb(0x567b54), srgb(0x6d9367), srgb(0x88ab7e));
            faceted_crown(&mut s, vec3(0.0, 0.58, 0.0), [0.84, 0.40, 0.80], 8, 3, bot, mid, top, Matte);
            faceted_crown(&mut s, vec3(0.42, 0.52, -0.18), [0.44, 0.30, 0.42], 6, 3, bot, mid, top, Matte);
            faceted_crown(&mut s, vec3(-0.38, 0.54, 0.22), [0.42, 0.30, 0.40], 6, 3, bot, mid, top, Matte);
        }
        OutdoorPropKind::StreetLamp => {
            let (dark_steel, pole_steel) = (srgb(0x3a414a), srgb(0x49515c));
            s.feature = OUTDOOR_ROLE_ARCH;
            // Base plinth collar + slender tapered architectural column.
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.09, 0.24, 0.17, 6, 0.0, dark_steel, dark_steel, Metal);
            tapered_prism(&mut s, 0.0, 0.0, 0.09, 0.95, 0.15, 0.09, 6, 0.0, pole_steel, dark_steel, Metal);
            // Gentle curved/angled cantilever arm reaching toward +X (out over roadway).
            box_part(&mut s, 0.55, 0.0, 0.915, [1.18, 0.024, 0.13], pole_steel, pole_steel, Metal);
            box_part(&mut s, 1.50, 0.0, 0.942, [0.95, 0.022, 0.12], pole_steel, pole_steel, Metal);
            // Sleek architectural dark top hood over the luminaire head.
            box_part(&mut s, 2.22, 0.0, 0.978, [0.86, 0.022, 0.48], dark_steel, dark_steel, Metal);
            // Luminaire frosted diffuser lens (wrap-around band + bottom so it reads cleanly from both oblique overview and street level).
            s.feature = OUTDOOR_ROLE_LAMP_GLOW;
            let lens = srgb(0xf4efe4);
            box_part(&mut s, 2.22, 0.0, 0.942, [0.76, 0.036, 0.40], lens, lens, Matte);
        }
        OutdoorPropKind::TrafficSignal => {
            let (pole_col, housing_col) = (srgb(0x525a64), srgb(0x333941));
            s.feature = OUTDOOR_ROLE_ARCH;
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.09, 0.18, 0.13, 6, 0.0, pole_col, pole_col, Metal);
            tapered_prism(&mut s, 0.0, 0.0, 0.09, 0.98, 0.11, 0.085, 6, 0.0, pole_col, pole_col, Metal);
            // Horizontal cantilever arm along +X.
            box_part(&mut s, 0.90, 0.0, 0.87, [1.80, 0.036, 0.12], pole_col, pole_col, Metal);
            // Dark architectural signal housing + top visor.
            box_part(&mut s, 1.12, 0.0, 0.81, [1.34, 0.125, 0.34], housing_col, housing_col, Matte);
            box_part(&mut s, 1.12, 0.0, 0.935, [1.38, 0.018, 0.40], housing_col, housing_col, Matte);
            // Subtle muted red / amber / green lenses on both traffic-facing sides (+Z and -Z).
            s.feature = OUTDOOR_ROLE_SIGNAL_LENS;
            for (x, hex) in [(0.74, 0xc8554d), (1.12, 0xd8a344), (1.50, 0x4ca068)] {
                let col = srgb(hex);
                for z in [-0.175, 0.175] {
                    box_part(&mut s, x, z, 0.838, [0.22, 0.068, 0.025], col, col, Matte);
                }
            }
        }
        OutdoorPropKind::BusShelter => {
            let (steel, roof_top, screen, bench_wood) = (srgb(0x3e4650), srgb(0xd8dde0), srgb(0x9cb2bf), srgb(0xc6b097));
            s.feature = OUTDOOR_ROLE_ARCH;
            // Slim rear support columns.
            for z in [-0.74, 0.74] {
                box_part(&mut s, -0.32, z, 0.0, [0.09, 0.91, 0.09], steel, steel, Metal);
            }
            // Cantilevered flat architectural canopy roof (light aluminum top, dark steel fascia).
            box_part(&mut s, 0.02, 0.0, 0.90, [0.88, 0.075, 1.92], steel, roof_top, Metal);
            // Frosted-slate back wind-screen + upper/lower architectural rails.
            box_part(&mut s, -0.32, 0.0, 0.14, [0.035, 0.70, 1.44], screen, screen, Matte);
            box_part(&mut s, -0.32, 0.0, 0.84, [0.06, 0.05, 1.52], steel, steel, Metal);
            box_part(&mut s, -0.32, 0.0, 0.11, [0.06, 0.04, 1.52], steel, steel, Metal);
            // Compact end wind-break return panel for crisp 3D silhouette.
            box_part(&mut s, -0.10, -0.74, 0.14, [0.46, 0.70, 0.04], screen, screen, Matte);
            box_part(&mut s, -0.10, -0.74, 0.84, [0.50, 0.05, 0.06], steel, steel, Metal);
            // Waiting bench along the back panel.
            box_part(&mut s, -0.14, 0.0, 0.16, [0.24, 0.045, 1.18], bench_wood, bench_wood, Matte);
            for z in [-0.46, 0.46] {
                box_part(&mut s, -0.14, z, 0.0, [0.18, 0.16, 0.05], steel, steel, Metal);
            }
        }
        OutdoorPropKind::Statue => {
            s.feature = OUTDOOR_ROLE_ARCH;
            // Two-tier chamfered stone plinth.
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.14, 0.74, 0.70, 8, 0.39, srgb(0xcfcac0), srgb(0xdcd8cf), Matte);
            tapered_prism(&mut s, 0.0, 0.0, 0.14, 0.46, 0.50, 0.42, 8, 0.39, srgb(0xd8d3ca), srgb(0xe3dfd7), Matte);
            // Refined bronze patina vertical sculpture / bust silhouette.
            tapered_prism(&mut s, 0.0, 0.0, 0.46, 0.80, 0.25, 0.17, 6, 0.0, srgb(0x576d62), srgb(0x677f73), Metal);
            faceted_crown(&mut s, vec3(0.0, 0.88, 0.0), [0.16, 0.12, 0.16], 6, 3, srgb(0x4e6358), srgb(0x5e766a), srgb(0x708a7d), Metal);
        }
        OutdoorPropKind::Bench => {
            let (steel, wood) = (srgb(0x434b54), srgb(0xc3a88a));
            s.feature = OUTDOOR_ROLE_ARCH;
            box_part(&mut s, 0.0, 0.0, 0.50, [0.46, 0.08, 1.80], wood, wood, Matte);
            box_part(&mut s, -0.20, 0.0, 0.58, [0.07, 0.42, 1.80], wood, wood, Matte);
            for z in [-0.70, 0.70] {
                box_part(&mut s, 0.0, z, 0.0, [0.40, 0.50, 0.08], steel, steel, Metal);
            }
        }
        OutdoorPropKind::Bollard => {
            s.feature = OUTDOOR_ROLE_ARCH;
            tapered_prism(&mut s, 0.0, 0.0, 0.0, 0.90, 0.92, 0.78, 8, 0.0, srgb(0x3f4650), srgb(0x4d5560), Metal);
            tapered_prism(&mut s, 0.0, 0.0, 0.90, 1.00, 0.80, 0.72, 8, 0.0, srgb(0xc0c7ce), srgb(0xd4dae0), Metal);
        }
        OutdoorPropKind::Kiosk => {
            let (steel, body, roof) = (srgb(0x3f4752), srgb(0xd8d5ce), srgb(0x4c5561));
            s.feature = OUTDOOR_ROLE_ARCH;
            box_part(&mut s, 0.0, 0.0, 0.0, [1.50, 0.40, 1.80], steel, body, Matte);
            box_part(&mut s, 0.0, 0.0, 0.40, [1.40, 0.42, 1.70], body, body, Matte);
            box_part(&mut s, 0.0, 0.0, 0.82, [1.85, 0.18, 2.15], roof, srgb(0xcfd4d8), Metal);
        }
    }
    s
}

/// Soft radial warm-gold ground pool disc directly beneath a street lamp's
/// luminaire head (`x = 2.2 * radius_m`, `y = 0.008 * height_m`), alpha-blended
/// in Dark mode only via `OUTDOOR_ROLE_LAMP_POOL`.
fn build_lamp_glow_pool() -> TriSoup {
    let mut s = TriSoup::new();
    s.feature = OUTDOOR_ROLE_LAMP_POOL;
    let cx = 2.2f32;
    let y = 0.008f32;
    let r_mid = 2.6f32;
    let r_out = 6.2f32;
    let sides = 12usize;
    let c_center = [255, 220, 140, 230];
    let c_mid = [255, 210, 120, 92];
    let c_edge = [255, 200, 100, 0];
    let center = vec3(cx, y, 0.0);
    let ring = |r: f32, i: usize| -> Vec3 {
        let (sin, cos) = ((i as f32 / sides as f32) * TAU).sin_cos();
        vec3(cx + cos * r, y, sin * r)
    };
    for i in 0..sides {
        let j = (i + 1) % sides;
        let (m0, m1) = (ring(r_mid, i), ring(r_mid, j));
        let (o0, o1) = (ring(r_out, i), ring(r_out, j));
        // Wound CCW seen from +Y so normal points +Y.
        s.tri_colored([center, m1, m0], [c_center, c_mid, c_mid], MaterialClass::Matte);
        s.tri_colored([m0, m1, o1], [c_mid, c_mid, c_edge], MaterialClass::Matte);
        s.tri_colored([m0, o1, o0], [c_mid, c_edge, c_edge], MaterialClass::Matte);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_prop_kinds_and_converts_enu_to_y_up() {
        let json = serde_json::json!({
            "schema_version": "1.0",
            "props": [
                { "kind": "street_lamp", "pos": [10.0, 20.0, 1.5], "yaw_rad": -0.75, "height_m": 6.5, "radius_m": 0.6, "source": "plateau" },
                { "kind": "street_tree_broadleaf", "pos": [-5.0, 12.0, 0.2], "yaw_rad": 0.0, "height_m": 6.0, "radius_m": 2.1 },
                { "kind": "street_tree_conifer", "pos": [-8.0, 14.0, 0.2], "height_m": 7.5, "radius_m": 1.6 },
                { "kind": "shrub_bed", "pos": [2.0, -4.0, 0.0], "height_m": 0.9, "radius_m": 1.8 },
                { "kind": "traffic_signal", "pos": [15.0, 5.0, 0.5], "yaw_rad": 1.57, "height_m": 5.0, "radius_m": 0.8 },
                { "kind": "bus_shelter", "pos": [20.0, -10.0, 0.4], "yaw_rad": -0.5, "height_m": 3.0, "radius_m": 2.2 },
                { "kind": "statue", "pos": [0.0, 30.0, 1.0], "height_m": 1.5, "radius_m": 1.0 },
                { "kind": "bench", "pos": [3.0, 4.0, 0.0] },
                { "kind": "bollard", "pos": [4.0, 5.0, 0.0] },
                { "kind": "kiosk", "pos": [6.0, 7.0, 0.0] }
            ]
        });
        let parsed = OutdoorProps::parse("context/props.json", &serde_json::to_vec(&json).unwrap(), 0.0).unwrap();
        assert_eq!(parsed.batches.len(), 10);
        assert_eq!(parsed.instance_count(), 10);

        let lamp = &parsed.batches[0];
        assert_eq!(lamp.kind, OutdoorPropKind::StreetLamp);
        let inst = lamp.instances[0];
        // ENU (10, 20, 1.5) -> Y-up (10, 1.5, -20).
        assert_eq!(inst.position, vec3(10.0, 1.5, -20.0));
        assert!((inst.yaw_rad - (-0.75)).abs() < 1e-6);
        assert_eq!(inst.scale, [0.6, 6.5, 0.6]);

        // Integer schema_version: 1 is accepted too.
        let int_doc = br#"{"schema_version":1,"props":[{"kind":"statue","pos":[1,2,3]}]}"#;
        let p2 = OutdoorProps::parse("context/props.json", int_doc, 2.5).unwrap();
        assert_eq!(p2.instance_count(), 1);
        assert_eq!(p2.batches[0].instances[0].street_y, 2.5);
    }

    #[test]
    fn skips_unknown_kinds_and_malformed_or_non_finite_entries() {
        let json = serde_json::json!({
            "schema_version": 1,
            "props": [
                { "kind": "future_drone_pad", "pos": [0.0, 0.0, 0.0], "height_m": 2.0, "radius_m": 1.0 },
                { "kind": "street_lamp", "pos": [1.0, 2.0], "height_m": 5.0 },
                { "kind": "street_lamp", "pos": ["bad", 2.0, 0.0], "height_m": 5.0 },
                { "kind": "street_lamp", "pos": [1.0, 2.0, 0.0], "height_m": -1.0 },
                { "kind": "street_lamp", "pos": [1.0, 2.0, 0.0], "radius_m": 0.0 },
                { "kind": "street_lamp", "pos": [1.0e9, 0.0, 0.0], "height_m": 5.0 },
                { "kind": "street_lamp", "pos": [1.0, 2.0, 0.0], "yaw_rad": "oops" },
                "not_an_object",
                { "kind": "street_lamp", "pos": [3.0, 4.0, 0.5], "yaw_rad": 0.25, "height_m": 6.0, "radius_m": 0.6 }
            ]
        });
        let parsed = OutdoorProps::parse("context/props.json", &serde_json::to_vec(&json).unwrap(), 0.0).unwrap();
        assert_eq!(parsed.instance_count(), 1);
        assert_eq!(parsed.batches[0].instances[0].position, vec3(3.0, 0.5, -4.0));

        // Unsupported or malformed schema_version strings/numbers fail cleanly.
        for bad_ver in [r#"{"schema_version":2,"props":[]}"#, r#"{"schema_version":"1.x","props":[]}"#, r#"{"schema_version":"1.","props":[]}"#] {
            assert!(OutdoorProps::parse("context/props.json", bad_ver.as_bytes(), 0.0).is_err(), "{bad_ver}");
        }
        assert!(OutdoorProps::parse("context/props.json", br#"{"schema_version":"1.2","props":[]}"#, 0.0).is_ok());
    }

    #[test]
    fn enforces_max_outdoor_props_cap() {
        let mut props = Vec::with_capacity(MAX_OUTDOOR_PROPS + 25);
        for i in 0..(MAX_OUTDOOR_PROPS + 25) {
            props.push(serde_json::json!({ "kind": "bollard", "pos": [i as f32 * 0.1, 0.0, 0.0] }));
        }
        let doc = serde_json::json!({ "schema_version": 1, "props": props });
        let parsed = OutdoorProps::parse("context/props.json", &serde_json::to_vec(&doc).unwrap(), 0.0).unwrap();
        assert_eq!(parsed.instance_count(), MAX_OUTDOOR_PROPS);
    }

    #[test]
    fn stylized_catalog_builds_valid_grounded_meshes_and_lamp_pool() {
        let catalog = OutdoorPropCatalog::stylized();
        assert_eq!(catalog.meshes.len(), OutdoorPropKind::ALL.len() + 1);
        for kind in OutdoorPropKind::ALL {
            let mesh = catalog.mesh(kind);
            assert!(mesh.triangle_count() >= 12 && mesh.triangle_count() <= 450, "{kind:?}: {} tris", mesh.triangle_count());
            assert!(mesh.bounds.min.y.abs() < 0.02, "{kind:?} must stand flush on ground: {:?}", mesh.bounds);
            assert!(mesh.bounds.max.y > 0.9 && mesh.bounds.max.y <= 1.05, "{kind:?} unit height: {:?}", mesh.bounds);
        }
        let pool = catalog.lamp_glow_pool();
        assert!(pool.triangle_count() >= 24);
        assert!(pool.bounds.min.y > 0.0 && pool.bounds.min.y < 0.02);
        assert!(pool.vertices.iter().all(|v| v.feature[0] == OUTDOOR_ROLE_LAMP_POOL));
    }
}
