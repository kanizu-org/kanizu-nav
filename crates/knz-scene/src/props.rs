//! `.knznav` v1.2 Layer A: instanced station props.
//!
//! Parses `3d/instances.json` (`schemas/instances.v1.schema.json`) into one
//! [`PropBatch`] per `catalog_id`, sorted by floor so the instances a cutaway
//! leaves visible are always one contiguous range — one instanced draw call
//! per catalog entry, whatever the active floor.
//!
//! The 15 `stanavi-props-v1` meshes are app-bundled, not package data. Until
//! the Blender-authored pack lands (ADR-06), [`PropCatalog::stanavi_v1`]
//! provides procedural stand-ins inside the same budget (`<= 400` triangles,
//! zero textures, `Palette::StaNavi` vertex colours, `+X` forward, origin on
//! the floor) so the instancing path is exercised end to end.

use std::ops::Range;

use crate::error::SceneError;
use crate::glb::FloorRef;
use crate::json_val as jv;
use crate::math::{vec3, Vec3};
use crate::mesh::{MaterialClass, MeshChunk, TriSoup, LEVEL_EPS};
use crate::palette::Palette;

pub const CATALOG_VERSION: &str = "stanavi-props-v1";

macro_rules! catalog {
    ($($variant:ident => $name:literal),+ $(,)?) => {
        /// The locked 15-entry clean-room prop set.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(u8)]
        pub enum CatalogId { $($variant),+ }

        impl CatalogId {
            pub const ALL: [Self; 15] = [$(Self::$variant),+];

            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }

            pub fn parse(id: &str) -> Option<Self> {
                match id { $($name => Some(Self::$variant),)+ _ => None }
            }
        }
    };
}

catalog! {
    TicketGateCabinet => "ticket_gate_cabinet",
    TicketGateFlapperPair => "ticket_gate_flapper_pair",
    TicketMachine => "ticket_machine",
    FareAdjuster => "fare_adjuster",
    CoinLockerBayS => "coin_locker_bay_s",
    CoinLockerBayM => "coin_locker_bay_m",
    CoinLockerBayL => "coin_locker_bay_l",
    CoinLockerKiosk => "coin_locker_kiosk",
    PsdModule5m => "psd_module_5m",
    ColumnRound => "column_round",
    ColumnSquare => "column_square",
    Bench => "bench",
    SignboardHanging => "signboard_hanging",
    TrainCarCommuter => "train_car_commuter",
    TrainCarExpress => "train_car_express",
}

struct RawInstances {
    schema_version: u32,
    asset_catalog_version: String,
    coordinate_frame: String,
    instances: Vec<RawInstance>,
}

struct RawInstance {
    catalog_id: String,
    floor_ordinal: i32,
    level_id: String,
    position: [f32; 3],
    yaw_rad: f32,
    scale: Option<[f32; 3]>,
    unit_id: Option<String>,
    asset_id: Option<String>,
    variant: Option<String>,
}

#[inline(never)]
fn parse_raw_instances(bytes: &[u8]) -> Result<RawInstances, String> {
    let mut r = jv::JsonSlice::new(bytes);
    let (mut schema_version, mut asset_catalog_version, mut coordinate_frame, mut instances) = (None, None, None, None);
    let mut seen = 0u32;
    r.object(&mut |k, r| {
        match k {
            "schema_version" => {
                jv::mark(&mut seen, 0, k)?;
                schema_version = Some(r.read_u32()?);
            }
            "asset_catalog_version" => {
                jv::mark(&mut seen, 1, k)?;
                asset_catalog_version = Some(r.read_string()?);
            }
            "coordinate_frame" => {
                jv::mark(&mut seen, 2, k)?;
                coordinate_frame = Some(r.read_string()?);
            }
            "instances" => {
                jv::mark(&mut seen, 3, k)?;
                let mut list = Vec::new();
                r.array(&mut |r| {
                    let (mut catalog_id, mut floor_ordinal, mut level_id, mut position, mut yaw_rad) = (None, None, None, None, None);
                    let (mut scale, mut unit_id, mut asset_id, mut variant) = (None, None, None, None);
                    let mut iseen = 0u32;
                    r.object(&mut |ik, r| {
                        match ik {
                            "catalog_id" => {
                                jv::mark(&mut iseen, 0, ik)?;
                                catalog_id = Some(r.read_string()?);
                            }
                            "floor_ordinal" => {
                                jv::mark(&mut iseen, 1, ik)?;
                                floor_ordinal = Some(r.read_i32()?);
                            }
                            "level_id" => {
                                jv::mark(&mut iseen, 2, ik)?;
                                level_id = Some(r.read_string()?);
                            }
                            "position" => {
                                jv::mark(&mut iseen, 3, ik)?;
                                position = Some(r.read_f32_arr("position")?);
                            }
                            "yaw_rad" => {
                                jv::mark(&mut iseen, 4, ik)?;
                                yaw_rad = Some(r.read_f32()?);
                            }
                            "scale" => {
                                jv::mark(&mut iseen, 5, ik)?;
                                scale = r.opt_f32_arr("scale")?;
                            }
                            "unit_id" => {
                                jv::mark(&mut iseen, 6, ik)?;
                                unit_id = r.opt_string()?;
                            }
                            "asset_id" => {
                                jv::mark(&mut iseen, 7, ik)?;
                                asset_id = r.opt_string()?;
                            }
                            "variant" => {
                                jv::mark(&mut iseen, 8, ik)?;
                                variant = r.opt_string()?;
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    list.push(RawInstance {
                        catalog_id: catalog_id.ok_or_else(|| "missing `catalog_id`".to_owned())?,
                        floor_ordinal: floor_ordinal.ok_or_else(|| "missing `floor_ordinal`".to_owned())?,
                        level_id: level_id.ok_or_else(|| "missing `level_id`".to_owned())?,
                        position: position.ok_or_else(|| "missing `position`".to_owned())?,
                        yaw_rad: yaw_rad.ok_or_else(|| "missing `yaw_rad`".to_owned())?,
                        scale,
                        unit_id,
                        asset_id,
                        variant,
                    });
                    Ok(())
                })?;
                instances = Some(list);
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    r.finish()?;
    Ok(RawInstances {
        schema_version: schema_version.ok_or_else(|| "missing `schema_version`".to_owned())?,
        asset_catalog_version: asset_catalog_version.ok_or_else(|| "missing `asset_catalog_version`".to_owned())?,
        coordinate_frame: coordinate_frame.ok_or_else(|| "missing `coordinate_frame`".to_owned())?,
        instances: instances.ok_or_else(|| "missing `instances`".to_owned())?,
    })
}

/// One placement, in world space (glTF Y-up metres, explode factor 1).
#[derive(Debug, Clone, PartialEq)]
pub struct PropInstance {
    pub position: Vec3,
    /// Counter-clockwise about `+Y`, `0` facing `+X` (east).
    pub yaw_rad: f32,
    pub scale: [f32; 3],
    /// World `y` of the floor it stands on; explosion lifts it with that floor.
    pub floor_y: f32,
    pub level_id: String,
    pub unit_id: Option<String>,
    pub asset_id: Option<String>,
    pub variant: Option<String>,
}

/// GPU layout of one instance: `[x, y, z, yaw]`, `[sx, sy, sz, floor_y]`.
pub type InstanceRaw = [f32; 8];
pub const INSTANCE_STRIDE: usize = 32;

/// Every placement of one catalog entry, sorted by `floor_y`.
#[derive(Debug, Clone)]
pub struct PropBatch {
    pub catalog: CatalogId,
    pub instances: Vec<PropInstance>,
}

impl PropBatch {
    pub fn raw(&self) -> Vec<InstanceRaw> {
        self.instances.iter().map(|i| [i.position.x, i.position.y, i.position.z, i.yaw_rad, i.scale[0], i.scale[1], i.scale[2], i.floor_y]).collect()
    }

    /// The contiguous run of instances standing on floors in `lo_y..=hi_y`.
    pub fn range_between(&self, lo_y: f32, hi_y: f32) -> Range<u32> {
        let start = self.instances.partition_point(|i| i.floor_y < lo_y - LEVEL_EPS);
        let end = self.instances.partition_point(|i| i.floor_y <= hi_y + LEVEL_EPS);
        start as u32..end.max(start) as u32
    }
}

#[derive(Debug, Clone, Default)]
pub struct PropInstances {
    pub asset_catalog_version: String,
    /// At most one batch per catalog id, in catalog order.
    pub batches: Vec<PropBatch>,
}

impl PropInstances {
    pub fn instance_count(&self) -> usize {
        self.batches.iter().map(|b| b.instances.len()).sum()
    }

    /// Parses `instances.json`. `floors` (sorted bottom-up) resolves
    /// `floor_ordinal`; `manifest_catalog_version` is
    /// `manifest.asset_catalog_version`, which must match when present. Only
    /// [`CATALOG_VERSION`] placements can be resolved against the bundled meshes.
    pub fn parse(entry: &str, bytes: &[u8], floors: &[FloorRef], manifest_catalog_version: Option<&str>) -> Result<Self, SceneError> {
        let raw = parse_raw_instances(bytes).map_err(|e| SceneError::schema(entry, e))?;
        let fail = |message: String| Err(SceneError::schema(entry, message));
        if raw.schema_version != 1 {
            return fail(format!("schema_version: expected 1, found {}", raw.schema_version));
        }
        let version = &raw.asset_catalog_version;
        let well_formed = version.rsplit_once("-v").is_some_and(|(name, n)| {
            !name.is_empty()
                && !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
                && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        });
        if !well_formed {
            return fail(format!("asset_catalog_version: {version:?} does not match ^[a-z0-9-]+-v[0-9]+$"));
        }
        if manifest_catalog_version.is_some_and(|m| m != version) {
            return fail(format!("asset_catalog_version: {version:?} differs from the manifest's"));
        }
        if version != CATALOG_VERSION {
            return Err(SceneError::UnsupportedCatalog { entry: entry.to_owned(), version: version.clone() });
        }
        let z_up = match raw.coordinate_frame.as_str() {
            "gltf_y_up_m" => false,
            "local_z_up_m" => true,
            other => return fail(format!("coordinate_frame: unsupported {other:?}")),
        };

        let mut batches: Vec<PropBatch> = Vec::new();
        for (i, inst) in raw.instances.into_iter().enumerate() {
            let Some(catalog) = CatalogId::parse(&inst.catalog_id) else {
                return fail(format!("instances.{i}.catalog_id: {:?} is not in {CATALOG_VERSION}", inst.catalog_id));
            };
            let scale = inst.scale.unwrap_or([1.0; 3]);
            if !(inst.position.iter().all(|v| v.is_finite()) && inst.yaw_rad.is_finite() && scale.iter().all(|s| s.is_finite() && *s > 0.0)) {
                return fail(format!("instances.{i}: position, yaw_rad and scale must be finite, scale > 0"));
            }
            if inst.level_id.is_empty() {
                return fail(format!("instances.{i}.level_id: must not be empty"));
            }
            for (field, value) in [("unit_id", &inst.unit_id), ("asset_id", &inst.asset_id), ("variant", &inst.variant)] {
                if value.as_deref() == Some("") {
                    return fail(format!("instances.{i}.{field}: must not be empty when present"));
                }
            }
            let [x, y, z] = inst.position;
            let (position, scale) = if z_up { (vec3(x, z, -y), [scale[0], scale[2], scale[1]]) } else { (vec3(x, y, z), scale) };
            let floor_y = floors
                .iter()
                .find(|f| f.ordinal == inst.floor_ordinal)
                .or_else(|| floors.iter().rev().find(|f| f.y <= position.y + 0.5))
                .map_or(position.y, |f| f.y);
            let instance = PropInstance {
                position,
                yaw_rad: inst.yaw_rad,
                scale,
                floor_y,
                level_id: inst.level_id,
                unit_id: inst.unit_id,
                asset_id: inst.asset_id,
                variant: inst.variant,
            };
            match batches.iter_mut().find(|b| b.catalog == catalog) {
                Some(batch) => batch.instances.push(instance),
                None => batches.push(PropBatch { catalog, instances: vec![instance] }),
            }
        }
        knz_core::sort::insertion_sort_by(&mut batches, |a, b| a.catalog.cmp(&b.catalog));
        for batch in &mut batches {
            let mut order: Vec<usize> = (0..batch.instances.len()).collect();
            knz_core::sort::shell_sort_by(&mut order, |&a, &b| batch.instances[a].floor_y.total_cmp(&batch.instances[b].floor_y).then(a.cmp(&b)));
            let mut slots: Vec<Option<PropInstance>> = batch.instances.drain(..).map(Some).collect();
            batch.instances.extend(order.into_iter().filter_map(|i| slots[i].take()));
        }
        Ok(Self { asset_catalog_version: raw.asset_catalog_version, batches })
    }
}

/// The app-bundled prop meshes, indexed by `CatalogId as usize`.
#[derive(Debug, Clone)]
pub struct PropCatalog {
    pub version: &'static str,
    pub meshes: Vec<MeshChunk>,
}

impl PropCatalog {
    pub fn mesh(&self, id: CatalogId) -> &MeshChunk {
        &self.meshes[id as usize]
    }

    /// Procedural stand-ins for the 15 catalog meshes.
    pub fn stanavi_v1(palette: &Palette) -> Self {
        let meshes = CatalogId::ALL
            .iter()
            .map(|&id| {
                let mut chunks = build(id, palette).into_chunks();
                debug_assert_eq!(chunks.len(), 1);
                chunks.pop().unwrap_or_default()
            })
            .collect();
        Self { version: CATALOG_VERSION, meshes }
    }
}

/// A box given by its footprint centre, size `(length along X, height, width along Z)` and base height.
// A footprint, a size and a paint: bundling them would only add ceremony at every call site.
#[allow(clippy::too_many_arguments)]
fn block(soup: &mut TriSoup, cx: f32, cz: f32, base: f32, size: [f32; 3], side: [u8; 4], top: [u8; 4], class: MaterialClass) {
    let (hx, hz) = (size[0] * 0.5, size[2] * 0.5);
    soup.aabb(vec3(cx - hx, base, cz - hz), vec3(cx + hx, base + size[1], cz + hz), side, top, class);
}

pub(crate) fn build(id: CatalogId, p: &Palette) -> TriSoup {
    use MaterialClass::{Matte, Metal};
    let mut s = TriSoup::new();
    let c = |srgb: crate::palette::Srgb| srgb.vertex();
    match id {
        CatalogId::TicketGateCabinet => {
            block(&mut s, 0.0, 0.0, 0.0, [1.5, 0.98, 0.26], c(p.gate_body), c(p.gate_body), Metal);
            block(&mut s, -0.52, 0.0, 0.98, [0.3, 0.035, 0.2], c(p.gate_reader), c(p.gate_reader), Metal);
            block(&mut s, 0.45, 0.0, 0.98, [0.42, 0.02, 0.2], c(p.gate_green), c(p.gate_green), Metal);
        }
        CatalogId::TicketGateFlapperPair => {
            for z in [-0.16, 0.16] {
                block(&mut s, 0.0, z, 0.38, [0.04, 0.5, 0.26], c(p.handrail), c(p.handrail), Metal);
            }
        }
        CatalogId::TicketMachine => {
            block(&mut s, 0.0, 0.0, 0.0, [0.6, 1.85, 0.9], c(p.gate_body), c(p.coping), Metal);
            block(&mut s, 0.31, 0.0, 0.95, [0.02, 0.55, 0.62], c(p.handrail), c(p.handrail), Metal);
            block(&mut s, 0.31, 0.0, 1.58, [0.02, 0.2, 0.82], c(p.gate_reader), c(p.gate_reader), Metal);
        }
        CatalogId::FareAdjuster => {
            block(&mut s, 0.0, 0.0, 0.0, [0.55, 1.6, 0.7], c(p.gate_body), c(p.coping), Metal);
            block(&mut s, 0.285, 0.0, 0.9, [0.02, 0.42, 0.46], c(p.handrail), c(p.handrail), Metal);
            block(&mut s, 0.285, 0.0, 1.38, [0.02, 0.16, 0.62], c(p.tactile), c(p.tactile), Metal);
        }
        CatalogId::CoinLockerBayS | CatalogId::CoinLockerBayM | CatalogId::CoinLockerBayL => {
            let columns = match id {
                CatalogId::CoinLockerBayS => 2,
                CatalogId::CoinLockerBayM => 4,
                _ => 6,
            };
            let width = columns as f32 * 0.45;
            block(&mut s, 0.0, 0.0, 0.0, [0.6, 1.9, width], c(p.unit_locker), c(p.coping), Metal);
            for col in 0..columns {
                let z = -width * 0.5 + 0.225 + col as f32 * 0.45;
                for row in 0..3 {
                    block(&mut s, 0.305, z, 0.12 + row as f32 * 0.6, [0.012, 0.52, 0.39], c(p.gate_body), c(p.gate_body), Metal);
                }
            }
        }
        CatalogId::CoinLockerKiosk => {
            block(&mut s, 0.0, 0.0, 0.0, [0.4, 1.5, 0.5], c(p.unit_locker), c(p.coping), Metal);
            block(&mut s, 0.205, 0.0, 0.95, [0.012, 0.36, 0.36], c(p.gate_reader), c(p.gate_reader), Metal);
        }
        CatalogId::PsdModule5m => {
            block(&mut s, 0.0, 0.0, 0.0, [5.0, 0.5, 0.16], c(p.gate_body), c(p.gate_body), Metal);
            block(&mut s, 0.0, 0.0, 0.5, [5.0, 0.72, 0.05], c(p.glass), c(p.glass), Matte);
            block(&mut s, 0.0, 0.0, 1.22, [5.0, 0.08, 0.16], c(p.rail), c(p.rail), Metal);
            for x in [-2.42, -0.9, 0.9, 2.42] {
                block(&mut s, x, 0.0, 0.5, [0.16, 0.72, 0.16], c(p.gate_body), c(p.gate_body), Metal);
            }
        }
        CatalogId::ColumnRound => {
            let ring: Vec<[f32; 2]> = (0..12).map(|i| (i as f32 / 12.0 * std::f32::consts::TAU).sin_cos()).map(|(sin, cos)| [cos * 0.4, sin * 0.4]).collect();
            s.prism(&ring, 0.0, 3.2, c(p.wall), c(p.wall_cap), MaterialClass::Paper);
        }
        CatalogId::ColumnSquare => block(&mut s, 0.0, 0.0, 0.0, [0.7, 3.2, 0.7], c(p.wall), c(p.wall_cap), MaterialClass::Paper),
        CatalogId::Bench => {
            block(&mut s, 0.0, 0.0, 0.4, [0.46, 0.06, 1.8], c(p.sleeper), c(p.bench_seat), Matte);
            block(&mut s, -0.2, 0.0, 0.46, [0.05, 0.4, 1.8], c(p.sleeper), c(p.bench_seat), Matte);
            for z in [-0.7, 0.7] {
                block(&mut s, 0.0, z, 0.0, [0.4, 0.4, 0.06], c(p.handrail), c(p.handrail), Metal);
            }
        }
        CatalogId::SignboardHanging => {
            block(&mut s, 0.0, 0.0, 2.5, [0.1, 0.36, 1.9], c(p.handrail), c(p.handrail), Metal);
            block(&mut s, 0.052, 0.0, 2.56, [0.01, 0.24, 1.7], c(p.tactile), c(p.tactile), Metal);
            block(&mut s, -0.052, 0.0, 2.56, [0.01, 0.24, 1.7], c(p.tactile), c(p.tactile), Metal);
            for z in [-0.75, 0.75] {
                block(&mut s, 0.0, z, 2.86, [0.03, 0.4, 0.03], c(p.rail), c(p.rail), Metal);
            }
        }
        CatalogId::TrainCarCommuter | CatalogId::TrainCarExpress => {
            let express = id == CatalogId::TrainCarExpress;
            let stripe = if express { c(p.gate_reader) } else { c(p.train_stripe) };
            let (len, width) = (20.0f32, 2.9f32);
            block(&mut s, 0.0, 0.0, 0.0, [len - 1.0, 0.8, width - 0.5], c(p.steel_rail), c(p.steel_rail), Metal);
            block(&mut s, 0.0, 0.0, 0.8, [len, 0.75, width], c(p.train_body), c(p.train_body), Metal);
            block(&mut s, 0.0, 0.0, 1.55, [len, 0.22, width + 0.02], stripe, stripe, Metal);
            block(&mut s, 0.0, 0.0, 1.77, [len, 0.95, width], c(p.train_body), c(p.train_body), Metal);
            block(&mut s, 0.0, 0.0, 1.92, [len - 1.6, 0.6, width + 0.03], c(p.handrail), c(p.handrail), Metal);
            block(&mut s, 0.0, 0.0, 2.72, [len - 0.6, 0.28, width - 0.5], c(p.coping), c(p.coping), Metal);
            if express {
                // Tapered nose at the +X end.
                let (x0, x1, hw) = (len * 0.5, len * 0.5 + 1.6, width * 0.5);
                let grey = c(p.train_body);
                let (a, b, cc, d) = (vec3(x0, 0.8, hw), vec3(x0, 0.8, -hw), vec3(x0, 2.72, -hw), vec3(x0, 2.72, hw));
                let tip_lo = vec3(x1, 0.8, 0.0);
                let tip_hi = vec3(x1, 1.9, 0.0);
                s.tri(a, tip_lo, tip_hi, grey, Metal);
                s.tri(a, tip_hi, d, grey, Metal);
                s.tri(b, tip_hi, tip_lo, grey, Metal);
                s.tri(b, cc, tip_hi, grey, Metal);
                s.tri(d, tip_hi, cc, c(p.handrail), Metal);
                s.tri(a, b, tip_lo, grey, Metal);
            }
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floors() -> Vec<FloorRef> {
        vec![FloorRef { ordinal: -1, y: -5.0 }, FloorRef { ordinal: 0, y: 0.0 }, FloorRef { ordinal: 1, y: 5.0 }]
    }

    const Y_UP: &str = "gltf_y_up_m";

    fn doc(frame: &str, instances: serde_json::Value) -> Vec<u8> {
        serde_json::to_vec(
            &serde_json::json!({ "schema_version": 1, "asset_catalog_version": CATALOG_VERSION, "coordinate_frame": frame, "instances": instances }),
        )
        .unwrap()
    }

    fn inst(id: &str, ordinal: i32, position: [f32; 3]) -> serde_json::Value {
        serde_json::json!({ "catalog_id": id, "floor_ordinal": ordinal, "level_id": format!("level-{ordinal}"), "position": position, "yaw_rad": 0.5 })
    }

    #[test]
    fn catalog_has_the_fifteen_locked_ids() {
        assert_eq!(CatalogId::ALL.len(), 15);
        for (i, id) in CatalogId::ALL.iter().enumerate() {
            assert_eq!(*id as usize, i);
            assert_eq!(CatalogId::parse(id.as_str()), Some(*id));
        }
        assert_eq!(CatalogId::parse("vending_machine"), None);
    }

    #[test]
    fn stand_in_meshes_respect_the_prop_budget() {
        let catalog = PropCatalog::stanavi_v1(&Palette::STA_NAVI);
        assert_eq!(catalog.meshes.len(), 15);
        for id in CatalogId::ALL {
            let mesh = catalog.mesh(id);
            assert!(mesh.triangle_count() >= 12 && mesh.triangle_count() <= 400, "{id:?}: {} triangles", mesh.triangle_count());
            // Stands on the floor, origin inside its footprint.
            assert!(mesh.bounds.min.y.abs() < 0.01 || id == CatalogId::SignboardHanging || id == CatalogId::TicketGateFlapperPair, "{id:?}: {:?}", mesh.bounds);
            assert!(mesh.bounds.min.x < 0.0 && mesh.bounds.max.x > 0.0);
        }
    }

    #[test]
    fn batches_one_per_catalog_id_sorted_by_floor() {
        let bytes = doc(
            Y_UP,
            serde_json::json!([
                inst("bench", 1, [1.0, 5.0, 0.0]),
                inst("column_round", 0, [0.0, 0.0, 0.0]),
                inst("bench", -1, [2.0, -5.0, 0.0]),
                inst("bench", 0, [3.0, 0.0, 0.0]),
                inst("bench", 0, [4.0, 0.0, 0.0])
            ]),
        );
        let props = PropInstances::parse("3d/instances.json", &bytes, &floors(), Some(CATALOG_VERSION)).unwrap();
        assert_eq!(props.batches.len(), 2);
        let bench = props.batches.iter().find(|b| b.catalog == CatalogId::Bench).unwrap();
        assert_eq!(bench.instances.iter().map(|i| i.floor_y).collect::<Vec<_>>(), vec![-5.0, 0.0, 0.0, 5.0]);
        // Coplanar instances on the same floor keep authored order.
        assert_eq!(bench.instances[1].position.x, 3.0);
        assert_eq!(bench.instances[2].position.x, 4.0);
        // Cutaway at 1F keeps B1F and 1F: one contiguous range.
        assert_eq!(bench.range_between(f32::NEG_INFINITY, 0.0), 0..3);
        // Plan at 1F.
        assert_eq!(bench.range_between(0.0, 0.0), 1..3);
        assert_eq!(bench.range_between(10.0, 10.0), 4..4);
        assert_eq!(bench.raw()[3], [1.0, 5.0, 0.0, 0.5, 1.0, 1.0, 1.0, 5.0]);
    }

    #[test]
    fn local_z_up_frame_is_converted() {
        let mut one = inst("ticket_machine", 0, [10.0, 20.0, 0.25]);
        one["scale"] = serde_json::json!([1.0, 2.0, 3.0]);
        let props = PropInstances::parse("i", &doc("local_z_up_m", serde_json::json!([one])), &floors(), None).unwrap();
        let i = &props.batches[0].instances[0];
        assert_eq!(i.position, vec3(10.0, 0.25, -20.0));
        assert_eq!(i.scale, [1.0, 3.0, 2.0]);
    }

    #[test]
    fn rejects_schema_violations() {
        let parse = |bytes: Vec<u8>, manifest: Option<&str>| PropInstances::parse("i", &bytes, &floors(), manifest);
        assert!(parse(doc(Y_UP, serde_json::json!([])), None).is_ok());
        assert!(parse(doc(Y_UP, serde_json::json!([inst("vending_machine", 0, [0.0; 3])])), None).is_err());
        assert!(parse(doc("ecef", serde_json::json!([])), None).is_err());
        assert!(parse(doc(Y_UP, serde_json::json!([])), Some("other-props-v2")).is_err());
        let mut bad_scale = inst("bench", 0, [0.0; 3]);
        bad_scale["scale"] = serde_json::json!([1.0, 0.0, 1.0]);
        assert!(parse(doc(Y_UP, serde_json::json!([bad_scale])), None).is_err());
        let versioned = |version: &str| {
            serde_json::to_vec(&serde_json::json!({ "schema_version": 1, "asset_catalog_version": version, "coordinate_frame": Y_UP, "instances": [] }))
                .unwrap()
        };
        assert!(matches!(parse(versioned("Props_V1"), None), Err(SceneError::Schema { .. })));
        // Well formed, and the manifest agrees, but not a catalog this build bundles.
        for manifest in [None, Some("stanavi-props-v2")] {
            match parse(versioned("stanavi-props-v2"), manifest) {
                Err(SceneError::UnsupportedCatalog { entry, version }) => assert_eq!((entry.as_str(), version.as_str()), ("i", "stanavi-props-v2")),
                other => panic!("expected an unsupported catalog, got {other:?}"),
            }
        }
    }

    #[test]
    fn coordinate_frame_is_required() {
        let missing = serde_json::to_vec(&serde_json::json!({ "schema_version": 1, "asset_catalog_version": CATALOG_VERSION, "instances": [] })).unwrap();
        match PropInstances::parse("i", &missing, &floors(), None) {
            Err(SceneError::Schema { message, .. }) => assert!(message.contains("coordinate_frame"), "{message}"),
            other => panic!("expected a schema error, got {other:?}"),
        }
    }

    #[test]
    fn optional_strings_must_not_be_empty() {
        for field in ["unit_id", "asset_id", "variant"] {
            let mut one = inst("bench", 0, [0.0; 3]);
            one[field] = "x".into();
            assert!(PropInstances::parse("i", &doc(Y_UP, serde_json::json!([one.clone()])), &floors(), None).is_ok(), "{field}");
            one[field] = "".into();
            match PropInstances::parse("i", &doc(Y_UP, serde_json::json!([one])), &floors(), None) {
                Err(SceneError::Schema { message, .. }) => assert!(message.contains(field), "{message}"),
                other => panic!("an empty {field} must be rejected, got {other:?}"),
            }
        }
    }
}
