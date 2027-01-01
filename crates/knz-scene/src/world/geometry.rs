//! Static geometry changes only on an origin / index / level change. Tile
//! vertices stay in their own tangent plane across all camera moves.
use super::*;
use crate::glb::{decode_glb, DecodeOptions};
use crate::math::{Aabb, Mat4};
use crate::mesh::{triangulate, MaterialClass, MeshChunk, TriSoup};
use crate::palette::Srgb;
use crate::plan::{FloorPlan, PlanFrame, PlanVertex, INK_SLOTS, NO_UNIT};
use crate::route::{RibbonMesh, RibbonVertex};
use crate::scene::{FrameSnapshot, RouteFrame};
use crate::{SceneAssets, SceneError};

const TILE_BYTES: usize = 40_000_000;
const GRID: f64 = 32768.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorldPass {
    Underground,
    Ground,
    Building,
    Shell,
    Fade,
}

#[derive(Clone, Debug)]
pub struct WorldMesh {
    pub chunk: Arc<MeshChunk>,
    pub model: Mat4,
    pub pass: WorldPass,
    pub alpha: f32,
}

impl PartialEq for WorldMesh {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.chunk, &other.chunk) && self.model == other.model && self.alpha == other.alpha && self.pass == other.pass
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WorldDraw {
    pub flat: Option<Arc<FloorPlan>>,
    pub meshes: Vec<WorldMesh>,
    /// Context bounds in package XZ. Inverted when there is no package.
    pub context: [f32; 4],
}

struct Tile {
    xy: [u32; 2],
    chunks: Vec<Arc<MeshChunk>>,
    bytes: usize,
    used: u64,
}

#[derive(Default)]
pub(super) struct Tiles {
    entries: Vec<Tile>,
    clock: u64,
}

impl Tiles {
    pub(super) fn clear(&mut self) {
        self.entries.clear();
    }
    fn bytes(&self) -> usize {
        self.entries.iter().map(|t| t.bytes).sum()
    }
}

fn tile_origin([x, y]: [u32; 2]) -> Anchor {
    let lat = (std::f64::consts::PI * (1. - 2. * (y as f64 + 0.5) / GRID)).sinh().atan().to_degrees();
    Anchor { lon: (x as f64 + 0.5) * 360. / GRID - 180., lat, elev_m: 0. }
}

fn tile_cell(p: Anchor) -> [u32; 2] {
    [((p.lon + 180.) / 360. * GRID) as u32, ((1. - p.lat.to_radians().tan().asinh() / std::f64::consts::PI) * 0.5 * GRID) as u32]
}

fn placement(origin: WorldFrame, xy: [u32; 2]) -> Mat4 {
    let tile = origin.tile(tile_origin(xy));
    let (s, c) = (tile.yaw_rad * 0.5).sin_cos();
    Mat4::from_trs(Vec3::from_enu(tile.offset).to_array(), [0., s, 0., c], [1.; 3])
}

pub(super) struct Geometry {
    scale: f32,
    plan: Option<Arc<FloorPlan>>,
    meshes: Vec<WorldMesh>,
    lines: Option<RouteFrame>,
}

fn polygon(plan: &mut FloorPlan, ring: &[[f32; 2]], ink: usize) {
    let offset = plan.vertices.len() as u32;
    plan.vertices.extend(ring.iter().map(|&position| PlanVertex { position, ink: ink as u16, unit: NO_UNIT }));
    plan.indices.extend(triangulate(ring).into_iter().flatten().map(|i| offset + i as u32));
}

fn strip(plan: &mut FloorPlan, path: &[[f32; 2]], ink: usize, r: f32) {
    for pair in path.windows(2) {
        let ([x, z], [a, b]) = (pair[0], pair[1]);
        let k = r / (a - x).hypot(b - z).max(0.001);
        let (u, v) = ((z - b) * k, (a - x) * k);
        polygon(plan, &[[x + u, z + v], [x - u, z - v], [a - u, b - v], [a + u, b + v]], ink);
    }
}

fn color(rgb: [u8; 3]) -> Srgb {
    Srgb(u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]))
}

fn dot([x, z]: [f32; 2], r: f32) -> [[f32; 2]; 12] {
    std::array::from_fn(|i| {
        let (s, c) = (i as f32 * std::f32::consts::TAU / 12.).sin_cos();
        [x + c * r, z + s * r]
    })
}

impl World {
    pub fn tile(&mut self, xy: [u32; 2], bytes: &[u8]) -> Result<(), SceneError> {
        if xy.iter().any(|&p| p >= 32768) || bytes.len() > TILE_BYTES {
            return Err(SceneError::glb("tile", "invalid z15 cell or size"));
        }
        let decoded = decode_glb("tile", bytes, &DecodeOptions::default())?;
        let chunks: Vec<_> = decoded.parts.into_iter().flat_map(|p| p.chunks).filter(MeshChunk::has_geometry).map(Arc::new).collect();
        let bytes = chunks.iter().map(|c| c.vertex_bytes() + c.index_bytes().next_multiple_of(4)).sum();
        if bytes == 0 || bytes > TILE_BYTES {
            return Err(SceneError::glb("tile", "empty or over GPU budget"));
        }
        self.evict_tile(xy);
        let tiles = &mut self.tiles;
        while tiles.entries.len() >= 25 || tiles.bytes() + bytes > TILE_BYTES {
            let oldest = tiles.entries.iter().enumerate().min_by_key(|(_, t)| t.used).unwrap().0;
            tiles.entries.remove(oldest);
        }
        tiles.clock += 1;
        tiles.entries.push(Tile { xy, chunks, bytes, used: tiles.clock });
        Ok(())
    }

    pub fn evict_tile(&mut self, xy: [u32; 2]) -> bool {
        let before = self.tiles.entries.len();
        self.tiles.entries.retain(|t| t.xy != xy);
        before != self.tiles.entries.len()
    }

    pub fn tile_stats(&self) -> (usize, usize) {
        (self.tiles.entries.len(), self.tiles.bytes())
    }
    pub fn tile_center(&self, camera: &Camera) -> [u32; 2] {
        tile_cell(self.center(camera))
    }

    fn xz(&self, p: PointE7) -> [f32; 2] {
        let [x, n, _] = self.origin.project(p, 0.);
        [x, -n]
    }
    fn path(&self, points: &[PointE7]) -> Vec<[f32; 2]> {
        points.iter().map(|&p| self.xz(p)).collect()
    }

    fn flat(&self, mpp: f32) -> FloorPlan {
        let mut plan = FloorPlan::default();
        if let Some(base) = &self.base {
            for (paths, ink) in [(&base.coast_e7, 0), (&base.water_e7, 1)] {
                for path in paths {
                    polygon(&mut plan, &self.path(path), ink);
                }
            }
            for path in &base.wards_e7 {
                strip(&mut plan, &self.path(path), 2, 0.55 * mpp);
            }
            for path in &base.rivers_e7 {
                strip(&mut plan, &self.path(path), 1, 1.4 * mpp);
            }
        }
        for (i, line) in self.index.lines.iter().enumerate().filter(|(i, _)| self.visible[*i]) {
            for path in &line.path_e7 {
                strip(&mut plan, &self.path(path), 5 + i % (INK_SLOTS - 5), 1.6 * mpp);
            }
        }
        for s in &self.index.stations {
            for ring in &s.footprint_e7 {
                polygon(&mut plan, &self.path(ring), 3);
            }
            let center = self.xz(s.center_e7);
            let r = if s.indoor { 5. } else { 3.5 };
            polygon(&mut plan, &dot(center, r * mpp), 3);
            polygon(&mut plan, &dot(center, (r - 1.6) * mpp), 4);
        }
        if crate::rail::ENABLED {
            for train in &self.trains {
                if !self.visible[train.line] {
                    continue;
                }
                let center = self.xz(train.point);
                polygon(&mut plan, &dot(center, 5. * mpp), 4);
                polygon(&mut plan, &dot(center, 3.8 * mpp), 5 + train.line % (INK_SLOTS - 5));
            }
        }
        plan
    }

    fn inks(&self, dark: bool) -> PlanFrame {
        let mut plan = PlanFrame { draw_shell: true, alpha: 1., ..Default::default() };
        let colors = if dark { [0x293448, 0x0e223e, 0x485466, 0x99e2df, 0x203040] } else { [0xeeeae0, 0xb4dbea, 0xceccbf, 0x244665, 0xffffff] };
        for (i, c) in colors.into_iter().map(Srgb).chain(self.index.lines.iter().map(|l| color(l.color_rgb))).take(INK_SLOTS).enumerate() {
            let [r, g, b] = c.linear();
            plan.inks[i] = [r, g, b, 1.];
        }
        plan
    }

    fn corridor(&self, scale: f32) -> Geometry {
        let mut meshes = Vec::new();
        let mut add = |soup: TriSoup, pass, alpha| {
            for chunk in soup.into_chunks() {
                meshes.push(WorldMesh { model: chunk.model, chunk: Arc::new(chunk), pass, alpha });
            }
        };
        let (mut below, mut above) = (TriSoup::new(), TriSoup::new());
        let ground = -self.origin.anchor().elev_m as f32;
        for s in &self.index.stations {
            let [x, z] = self.xz(s.center_e7);
            if x.abs().max(z.abs()) > 12000. {
                continue;
            }
            for shell in &s.shell {
                let ring = self.path(&s.footprint_e7[shell.ring]);
                let (lo, hi) = (shell.bottom_mm as f32 / 1000., shell.top_mm as f32 / 1000.);
                let (wall, roof) = (Srgb(0x24738c).vertex(), Srgb(0x58acbf).vertex());
                if lo < 0. {
                    below.prism(&ring, ground + lo, ground + hi.min(-0.05), wall, roof, MaterialClass::Matte);
                }
                if hi > 0. {
                    above.prism(&ring, ground + lo.max(0.), ground + hi, wall, roof, MaterialClass::Matte);
                }
            }
            if s.shell.is_empty() {
                let ink = Srgb(0x256783).vertex();
                above.prism(&dot([x, z], (scale * 4.).max(10.)), ground, ground + 3., ink, ink, MaterialClass::Matte);
            }
        }
        add(below, WorldPass::Underground, 1.);
        let mut plane = TriSoup::new();
        let p = |x, z| vec3(x, ground, z);
        let r = 16000.;
        plane.quad(p(-r, -r), p(-r, r), p(r, r), p(r, -r), Srgb(0xeeeae0).vertex(), MaterialClass::Matte);
        add(plane, WorldPass::Ground, 0.82);
        add(above, WorldPass::Shell, 0.85);
        let lines = self.lines();
        Geometry { scale, meshes, lines, plan: None }
    }

    // Share the ribbon's two colour lanes and its screen-space expansion.
    // Negative chevron speed selects solid ink in both overlay.wgsl passes;
    // along_m is then a colour lane, not a distance or a dash phase.
    fn lines(&self) -> Option<RouteFrame> {
        let mut mesh = RibbonMesh { width_m: 2., chevron_speed_mps: -1., ..Default::default() };
        let mut colors = [[0.; 3]; 2];
        for (i, line) in self.index.lines.iter().enumerate().filter(|(i, _)| self.visible[*i]) {
            colors[i % 2] = color(line.color_rgb).linear();
            for path in &line.path_e7 {
                for segment in path.windows(2) {
                    if mesh.indices.len() >= 150000 {
                        break;
                    }
                    let [a, b] = [segment[0], segment[1]].map(|p| Vec3::from_enu(self.origin.project(p, 0.3)));
                    let offset = (b - a).cross(Vec3::UP).normalize_or(Vec3::ZERO);
                    let start = mesh.vertices.len() as u32;
                    for (position, sign) in [(a, -1.), (a, 1.), (b, -1.), (b, 1.)] {
                        mesh.vertices.push(RibbonVertex {
                            position: position.to_array(),
                            offset: (offset * sign).to_array(),
                            along_m: (i % 2) as f32,
                            across: sign,
                        });
                    }
                    mesh.indices.extend([0, 1, 2, 2, 1, 3].map(|j| start + j));
                }
            }
        }
        if mesh.indices.is_empty() {
            return None;
        }
        mesh.on_floor_end = mesh.indices.len() as u32;
        Some(RouteFrame {
            mesh: Arc::new(mesh),
            generation: 0,
            progress_m: 0.,
            color: colors[0],
            done_color: colors[1],
            rim_color: colors[0],
            casing_color: [0.9; 3],
            origin_color: [0.; 3],
            destination_color: [0.; 3],
            xray_alpha: 0.4,
            cue_along_m: -1.,
            upward_cut_along_m: -1.,
        })
    }

    /// Compute clip bounds from just the resident local scene. No world
    /// geometry enters the station's asset lists or changes its model matrix.
    pub fn prepare(&mut self, camera: &mut Camera, assets: &SceneAssets) {
        let mut bounds = assets.bounds;
        if self.mounted.is_none() {
            let rig = camera.rig();
            let r = rig.span * 0.8;
            let c = vec3(rig.x, 0., -rig.n);
            let h = vec3(r, 120., r);
            bounds = Aabb { min: c - h, max: c + h };
        }
        if self.level != Level::World {
            let center = self.tile_center(camera);
            let radius = if self.level == Level::Station { 1 } else { 2 };
            for tile in &mut self.tiles.entries {
                if !in_grid(tile.xy, center, radius) {
                    continue;
                }
                self.tiles.clock += 1;
                tile.used = self.tiles.clock;
                let model = placement(self.origin, tile.xy);
                for chunk in &tile.chunks {
                    bounds.union(&chunk.bounds.transformed(&model));
                }
            }
        }
        camera.set_clip_bounds(&bounds);
    }

    pub fn decorate(&mut self, frame: &mut FrameSnapshot, assets: &SceneAssets) {
        let mpp = frame.camera.metres_per_point();
        let mut draw = WorldDraw { context: [1., 1., -1., -1.], ..Default::default() };
        if self.mounted.is_none() || self.plan_alpha < 1. {
            if self.geometry.as_ref().is_none_or(|g| !(0.75..1.35).contains(&(mpp / g.scale))) {
                self.geometry = Some(if self.level == Level::World {
                    Geometry { scale: mpp, plan: Some(Arc::new(self.flat(mpp))), meshes: vec![], lines: None }
                } else {
                    self.corridor(mpp)
                });
            }
            let geo = self.geometry.as_ref().unwrap();
            if self.level == Level::World {
                draw.flat = geo.plan.clone();
                frame.plan = Some(self.inks(frame.dark_remap > 0.));
                frame.clear_color = frame.plan.as_ref().unwrap().inks[1];
            } else if self.mounted.is_none() {
                draw.meshes.clone_from(&geo.meshes);
                frame.route = geo.lines.clone();
                if crate::rail::ENABLED {
                    frame.rail.corridor = true;
                    // Batch by mesh and tint, independent of the provider's ordering.
                    for express in [false, true] {
                        for highlight in [false, true] {
                            for t in self.trains.iter().filter(|t| self.visible[t.line] && t.express == express && t.highlight == highlight) {
                                let [x, n, y] = self.origin.project(t.point, -7.);
                                let (s, c) = t.yaw.sin_cos();
                                for k in 0..t.cars {
                                    let d = (f32::from(t.cars) - 1. - 2. * f32::from(k)) * 10.;
                                    frame.rail.push(
                                        crate::rail::RailCar { express, pos: [x + c * d, y, -n - s * d], yaw: t.yaw, length_scale: 0.97, level: 0, highlight },
                                        0.,
                                        0.,
                                    );
                                }
                            }
                        }
                    }
                }
            } else {
                for mut mesh in geo.meshes.iter().filter(|m| m.pass != WorldPass::Ground).cloned() {
                    mesh.pass = WorldPass::Ground;
                    mesh.alpha *= 1. - self.plan_alpha;
                    draw.meshes.push(mesh);
                }
                if let Some(plan) = &mut frame.plan {
                    plan.alpha *= self.plan_alpha;
                }
            }
        }
        if self.level != Level::World {
            let center = tile_cell(self.origin.unproject(frame.camera.rig.world_view().focus_enu));
            let radius = if self.level == Level::Station { 1 } else { 2 };
            if self.mounted.is_some() {
                let b = if assets.outdoor_bounds.is_empty() { assets.bounds } else { assets.outdoor_bounds };
                draw.context = [b.min.x, b.min.z, b.max.x, b.max.z];
            }
            for tile in self.tiles.entries.iter().filter(|t| in_grid(t.xy, center, radius)) {
                let model = placement(self.origin, tile.xy);
                for chunk in &tile.chunks {
                    draw.meshes.push(WorldMesh { model: model * chunk.model, chunk: chunk.clone(), pass: WorldPass::Building, alpha: 0.35 });
                }
            }
        }
        if self.opacity < 1. {
            let mut quad = TriSoup::new();
            quad.quad(vec3(-1., -1., 0.), vec3(1., -1., 0.), vec3(1., 1., 0.), vec3(-1., 1., 0.), [255; 4], MaterialClass::Matte);
            draw.meshes.push(WorldMesh {
                model: Mat4::IDENTITY,
                chunk: Arc::new(quad.into_chunks().remove(0)),
                pass: WorldPass::Fade,
                alpha: 1. - self.opacity,
            });
        }
        // Account for both depth and colour, and leave space for both line passes.
        let (mut calls, mut triangles) = (2, frame.route.as_ref().map_or(0, |r| r.mesh.triangle_count() * 2));
        if frame.rail.corridor {
            calls += frame.rail.runs.len();
            triangles += 256 * frame.rail.instances.len(); // conservative bound for the catalog cars
        }
        draw.meshes.retain(|m| {
            let passes = if matches!(m.pass, WorldPass::Building | WorldPass::Shell) { 2 } else { 1 };
            let cost = passes * m.chunk.triangle_count();
            if calls + passes > 60 || triangles + cost > 400000 {
                return false;
            }
            calls += passes;
            triangles += cost;
            true
        });
        frame.world = draw;
    }
}

fn in_grid([x, y]: [u32; 2], [cx, cy]: [u32; 2], r: u32) -> bool {
    x.abs_diff(cx) <= r && y.abs_diff(cy) <= r
}
