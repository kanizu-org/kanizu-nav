//! Presentation data only. The caller supplies already clipped car centres in prop coordinates.
use crate::props::{CatalogId, InstanceRaw, PropInstance};
use knz_core::{package::levels::LevelIdx, world::PointE7};

/// Native SDKs can supply their own frames. Only the browser module with
/// transit has a frame source; its sibling need not link the drawing path.
pub const ENABLED: bool = cfg!(any(not(target_arch = "wasm32"), feature = "web-rail"));

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RailCar {
    pub express: bool,
    pub pos: [f32; 3],
    pub yaw: f32,
    pub length_scale: f32,
    pub level: LevelIdx,
    pub highlight: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailFrame {
    pub revision: u64,
    pub cars: Vec<RailCar>,
    pub animating: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TrainDot {
    pub line: usize,
    pub point: PointE7,
    pub yaw: f32,
    pub express: bool,
    pub cars: u8,
    pub highlight: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub level: LevelIdx,
    /// East, south in metres.
    pub path: Vec<[f32; 2]>,
}

impl Track {
    pub(crate) fn near(&self, instance: &PropInstance) -> bool {
        self.path.windows(2).any(|w| {
            let [x, z] = w[0];
            let (dx, dz) = (w[1][0] - x, w[1][1] - z);
            let (a, b) = (instance.position.x - x, instance.position.z - z);
            let t = ((a * dx + b * dz) / (dx * dx + dz * dz).max(f32::EPSILON)).clamp(0., 1.);
            (a - t * dx).hypot(b - t * dz) <= 2.5
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RailDraw {
    pub instances: Vec<InstanceRaw>,
    pub runs: Vec<RailRun>,
    pub tint: [f32; 3],
    pub corridor: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RailRun {
    pub mesh: usize,
    pub range: std::ops::Range<u32>,
    pub recede: f32,
    pub highlight: bool,
}

impl RailDraw {
    pub(crate) fn push(&mut self, car: RailCar, floor_y: f32, recede: f32) {
        let [x, y, z] = car.pos;
        let i = self.instances.len() as u32;
        self.instances.push([x, y, z, car.yaw, car.length_scale, 1., 1., floor_y]);
        let mesh = usize::from(car.express);
        if let Some(run) = self.runs.last_mut().filter(|r| r.mesh == mesh && r.recede == recede && r.highlight == car.highlight) {
            run.range.end += 1;
        } else {
            self.runs.push(RailRun { mesh, range: i..i + 1, recede, highlight: car.highlight });
        }
    }
}

/// Same catalog meshes, also available when no station is mounted.
pub fn meshes() -> [crate::mesh::MeshChunk; 2] {
    [CatalogId::TrainCarCommuter, CatalogId::TrainCarExpress].map(|id| crate::props::build(id, &Default::default()).into_chunks().remove(0))
}
