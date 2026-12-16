//! `.knznav` v1.2 Layer B: parametric vertical circulation.
//!
//! Parses `3d/circulation_spec.json` (`schemas/circulation-spec.v1.schema.json`)
//! and synthesises stairs, escalators, ramps and elevator shafts as
//! vertex-coloured massing. Every piece is tagged with the storeys it spans
//! ([`Band`]), so a floor cutaway keeps the flights below the cut and one
//! storey-high slice of each elevator shaft per floor, and a floor explosion
//! stretches them between their floors.
//!
//! The spec's frame is `local_z_up_m`: `[x, y] = [+East, +North]`, `z` up.
//! World space is glTF Y-up, so a point maps as `(x, z, -y)`.

use serde::Deserialize;

use crate::error::SceneError;
use crate::glb::{FeatureKind, FeatureTable, FloorRef};
use crate::json_val as jv;
use crate::math::{vec3, Vec3};
use crate::mesh::{Band, Layer, MaterialClass, MeshChunk, TriSoup, LEVEL_EPS, NO_FEATURE};
use crate::palette::{Palette, Srgb};

pub const COORDINATE_FRAME: &str = "local_z_up_m";

#[derive(Debug, Clone, Deserialize)]
pub struct CirculationSpec {
    pub schema_version: u32,
    pub coordinate_frame: String,
    pub stairs: Vec<Stair>,
    pub escalators: Vec<Escalator>,
    pub elevators: Vec<Elevator>,
    pub ramps: Vec<Ramp>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Obb {
    pub center: [f32; 2],
    pub u: [f32; 2],
    pub v: [f32; 2],
    pub hu: f32,
    pub hv: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StairKind {
    Straight,
    L,
    U,
    T,
    Assembly,
    Irregular,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Stair {
    pub asset_id: String,
    pub unit_id: Option<String>,
    pub kind: StairKind,
    pub from_floor: i32,
    pub to_floor: i32,
    pub runs: Vec<StairRun>,
    pub landings: Vec<Landing>,
    pub outline_ring: Option<Vec<[f32; 2]>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct StairRun {
    pub obb: Obb,
    pub z0: f32,
    pub z1: f32,
    pub steps: u32,
    #[serde(default)]
    pub suppress_pos_v: bool,
    #[serde(default)]
    pub suppress_neg_v: bool,
    #[serde(default)]
    pub has_center_rail: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Landing {
    pub ring: Vec<[f32; 2]>,
    pub z_m: f32,
    pub branch_floor: Option<i32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Up,
    Down,
    Reversible,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Escalator {
    pub asset_id: String,
    pub unit_id: Option<String>,
    pub from_floor: i32,
    pub to_floor: i32,
    pub obb: Obb,
    pub z0: f32,
    pub z1: f32,
    pub direction: Direction,
    /// Flat landing past the +u end of the truss, independent of travel direction.
    #[serde(default)]
    pub upper_bridge_s_m: f32,
    #[serde(default)]
    pub suppress_pos_v: bool,
    #[serde(default)]
    pub suppress_neg_v: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Elevator {
    pub asset_id: String,
    pub unit_id: Option<String>,
    pub footprint_ring: Vec<[f32; 2]>,
    pub z_min: f32,
    pub z_max: f32,
    pub stops: Vec<Stop>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Stop {
    pub floor_ordinal: i32,
    pub level_id: Option<String>,
    pub z_m: f32,
    pub door_sides: Vec<[f32; 2]>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Ramp {
    pub asset_id: String,
    pub unit_id: Option<String>,
    pub from_floor: i32,
    pub to_floor: i32,
    pub obb: Obb,
    pub z0: f32,
    pub z1: f32,
    #[serde(default)]
    pub suppress_pos_v: bool,
    #[serde(default)]
    pub suppress_neg_v: bool,
}

fn finite2(v: [f32; 2]) -> bool {
    v[0].is_finite() && v[1].is_finite()
}

#[inline(never)]
fn parse_obb(r: &mut jv::JsonSlice<'_>) -> Result<Obb, String> {
    let (mut center, mut u, mut v, mut hu, mut hv) = (None, None, None, None, None);
    let mut seen = 0u32;
    r.object(&mut |k, r| {
        match k {
            "center" => {
                jv::mark(&mut seen, 0, k)?;
                center = Some(r.read_f32_arr("center")?);
            }
            "u" => {
                jv::mark(&mut seen, 1, k)?;
                u = Some(r.read_f32_arr("u")?);
            }
            "v" => {
                jv::mark(&mut seen, 2, k)?;
                v = Some(r.read_f32_arr("v")?);
            }
            "hu" => {
                jv::mark(&mut seen, 3, k)?;
                hu = Some(r.read_f32()?);
            }
            "hv" => {
                jv::mark(&mut seen, 4, k)?;
                hv = Some(r.read_f32()?);
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    Ok(Obb {
        center: center.ok_or_else(|| "missing `center`".to_owned())?,
        u: u.ok_or_else(|| "missing `u`".to_owned())?,
        v: v.ok_or_else(|| "missing `v`".to_owned())?,
        hu: hu.ok_or_else(|| "missing `hu`".to_owned())?,
        hv: hv.ok_or_else(|| "missing `hv`".to_owned())?,
    })
}

#[inline(never)]
fn parse_spec(bytes: &[u8]) -> Result<CirculationSpec, String> {
    let mut r = jv::JsonSlice::new(bytes);
    let (mut schema_version, mut coordinate_frame, mut stairs, mut escalators, mut elevators, mut ramps) = (None, None, None, None, None, None);
    let mut seen = 0u32;
    r.object(&mut |k, r| {
        match k {
            "schema_version" => {
                jv::mark(&mut seen, 0, k)?;
                schema_version = Some(r.read_u32()?);
            }
            "coordinate_frame" => {
                jv::mark(&mut seen, 1, k)?;
                coordinate_frame = Some(r.read_string()?);
            }
            "stairs" => {
                jv::mark(&mut seen, 2, k)?;
                let mut list = Vec::new();
                r.array(&mut |r| {
                    let (mut asset_id, mut unit_id, mut kind, mut from_floor, mut to_floor, mut runs, mut landings, mut outline_ring) =
                        (None, None, None, None, None, None, None, None);
                    let mut sseen = 0u32;
                    r.object(&mut |sk, r| {
                        match sk {
                            "asset_id" => {
                                jv::mark(&mut sseen, 0, sk)?;
                                asset_id = Some(r.read_string()?);
                            }
                            "unit_id" => {
                                jv::mark(&mut sseen, 1, sk)?;
                                unit_id = r.opt_string()?;
                            }
                            "kind" => {
                                jv::mark(&mut sseen, 2, sk)?;
                                kind = Some(match r.read_str()?.as_ref() {
                                    "straight" => StairKind::Straight,
                                    "l" => StairKind::L,
                                    "u" => StairKind::U,
                                    "t" => StairKind::T,
                                    "assembly" => StairKind::Assembly,
                                    "irregular" => StairKind::Irregular,
                                    other => return Err(format!("unknown stair kind {other:?}")),
                                });
                            }
                            "from_floor" => {
                                jv::mark(&mut sseen, 3, sk)?;
                                from_floor = Some(r.read_i32()?);
                            }
                            "to_floor" => {
                                jv::mark(&mut sseen, 4, sk)?;
                                to_floor = Some(r.read_i32()?);
                            }
                            "runs" => {
                                jv::mark(&mut sseen, 5, sk)?;
                                let mut rlist = Vec::new();
                                r.array(&mut |r| {
                                    let (mut obb, mut z0, mut z1, mut steps) = (None, None, None, None);
                                    let (mut suppress_pos_v, mut suppress_neg_v, mut has_center_rail) = (false, false, false);
                                    let mut rseen = 0u32;
                                    r.object(&mut |rk, r| {
                                        match rk {
                                            "obb" => {
                                                jv::mark(&mut rseen, 0, rk)?;
                                                obb = Some(parse_obb(r)?);
                                            }
                                            "z0" => {
                                                jv::mark(&mut rseen, 1, rk)?;
                                                z0 = Some(r.read_f32()?);
                                            }
                                            "z1" => {
                                                jv::mark(&mut rseen, 2, rk)?;
                                                z1 = Some(r.read_f32()?);
                                            }
                                            "steps" => {
                                                jv::mark(&mut rseen, 3, rk)?;
                                                steps = Some(r.read_u32()?);
                                            }
                                            "suppress_pos_v" => {
                                                jv::mark(&mut rseen, 4, rk)?;
                                                suppress_pos_v = r.read_bool()?;
                                            }
                                            "suppress_neg_v" => {
                                                jv::mark(&mut rseen, 5, rk)?;
                                                suppress_neg_v = r.read_bool()?;
                                            }
                                            "has_center_rail" => {
                                                jv::mark(&mut rseen, 6, rk)?;
                                                has_center_rail = r.read_bool()?;
                                            }
                                            _ => r.skip_value()?,
                                        }
                                        Ok(())
                                    })?;
                                    rlist.push(StairRun {
                                        obb: obb.ok_or_else(|| "missing `obb`".to_owned())?,
                                        z0: z0.ok_or_else(|| "missing `z0`".to_owned())?,
                                        z1: z1.ok_or_else(|| "missing `z1`".to_owned())?,
                                        steps: steps.ok_or_else(|| "missing `steps`".to_owned())?,
                                        suppress_pos_v,
                                        suppress_neg_v,
                                        has_center_rail,
                                    });
                                    Ok(())
                                })?;
                                runs = Some(rlist);
                            }
                            "landings" => {
                                jv::mark(&mut sseen, 6, sk)?;
                                let mut llist = Vec::new();
                                r.array(&mut |r| {
                                    let (mut ring, mut z_m, mut branch_floor) = (None, None, None);
                                    let mut lseen = 0u32;
                                    r.object(&mut |lk, r| {
                                        match lk {
                                            "ring" => {
                                                jv::mark(&mut lseen, 0, lk)?;
                                                ring = Some(r.read_vec_f32_2("ring")?);
                                            }
                                            "z_m" => {
                                                jv::mark(&mut lseen, 1, lk)?;
                                                z_m = Some(r.read_f32()?);
                                            }
                                            "branch_floor" => {
                                                jv::mark(&mut lseen, 2, lk)?;
                                                branch_floor = r.opt_i32()?;
                                            }
                                            _ => r.skip_value()?,
                                        }
                                        Ok(())
                                    })?;
                                    llist.push(Landing {
                                        ring: ring.ok_or_else(|| "missing `ring`".to_owned())?,
                                        z_m: z_m.ok_or_else(|| "missing `z_m`".to_owned())?,
                                        branch_floor,
                                    });
                                    Ok(())
                                })?;
                                landings = Some(llist);
                            }
                            "outline_ring" => {
                                jv::mark(&mut sseen, 7, sk)?;
                                outline_ring = r.opt_vec_f32_2("outline_ring")?;
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    list.push(Stair {
                        asset_id: asset_id.ok_or_else(|| "missing `asset_id`".to_owned())?,
                        unit_id,
                        kind: kind.ok_or_else(|| "missing `kind`".to_owned())?,
                        from_floor: from_floor.ok_or_else(|| "missing `from_floor`".to_owned())?,
                        to_floor: to_floor.ok_or_else(|| "missing `to_floor`".to_owned())?,
                        runs: runs.ok_or_else(|| "missing `runs`".to_owned())?,
                        landings: landings.ok_or_else(|| "missing `landings`".to_owned())?,
                        outline_ring,
                    });
                    Ok(())
                })?;
                stairs = Some(list);
            }
            "escalators" => {
                jv::mark(&mut seen, 3, k)?;
                let mut list = Vec::new();
                r.array(&mut |r| {
                    let (mut asset_id, mut unit_id, mut from_floor, mut to_floor, mut obb, mut z0, mut z1, mut direction) =
                        (None, None, None, None, None, None, None, None);
                    let (mut upper_bridge_s_m, mut suppress_pos_v, mut suppress_neg_v) = (0.0f32, false, false);
                    let mut eseen = 0u32;
                    r.object(&mut |ek, r| {
                        match ek {
                            "asset_id" => {
                                jv::mark(&mut eseen, 0, ek)?;
                                asset_id = Some(r.read_string()?);
                            }
                            "unit_id" => {
                                jv::mark(&mut eseen, 1, ek)?;
                                unit_id = r.opt_string()?;
                            }
                            "from_floor" => {
                                jv::mark(&mut eseen, 2, ek)?;
                                from_floor = Some(r.read_i32()?);
                            }
                            "to_floor" => {
                                jv::mark(&mut eseen, 3, ek)?;
                                to_floor = Some(r.read_i32()?);
                            }
                            "obb" => {
                                jv::mark(&mut eseen, 4, ek)?;
                                obb = Some(parse_obb(r)?);
                            }
                            "z0" => {
                                jv::mark(&mut eseen, 5, ek)?;
                                z0 = Some(r.read_f32()?);
                            }
                            "z1" => {
                                jv::mark(&mut eseen, 6, ek)?;
                                z1 = Some(r.read_f32()?);
                            }
                            "direction" => {
                                jv::mark(&mut eseen, 7, ek)?;
                                direction = Some(match r.read_str()?.as_ref() {
                                    "up" => Direction::Up,
                                    "down" => Direction::Down,
                                    "reversible" => Direction::Reversible,
                                    other => return Err(format!("unknown escalator direction {other:?}")),
                                });
                            }
                            "upper_bridge_s_m" => {
                                jv::mark(&mut eseen, 8, ek)?;
                                upper_bridge_s_m = r.read_f32()?;
                            }
                            "suppress_pos_v" => {
                                jv::mark(&mut eseen, 9, ek)?;
                                suppress_pos_v = r.read_bool()?;
                            }
                            "suppress_neg_v" => {
                                jv::mark(&mut eseen, 10, ek)?;
                                suppress_neg_v = r.read_bool()?;
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    list.push(Escalator {
                        asset_id: asset_id.ok_or_else(|| "missing `asset_id`".to_owned())?,
                        unit_id,
                        from_floor: from_floor.ok_or_else(|| "missing `from_floor`".to_owned())?,
                        to_floor: to_floor.ok_or_else(|| "missing `to_floor`".to_owned())?,
                        obb: obb.ok_or_else(|| "missing `obb`".to_owned())?,
                        z0: z0.ok_or_else(|| "missing `z0`".to_owned())?,
                        z1: z1.ok_or_else(|| "missing `z1`".to_owned())?,
                        direction: direction.ok_or_else(|| "missing `direction`".to_owned())?,
                        upper_bridge_s_m,
                        suppress_pos_v,
                        suppress_neg_v,
                    });
                    Ok(())
                })?;
                escalators = Some(list);
            }
            "elevators" => {
                jv::mark(&mut seen, 4, k)?;
                let mut list = Vec::new();
                r.array(&mut |r| {
                    let (mut asset_id, mut unit_id, mut footprint_ring, mut z_min, mut z_max, mut stops) = (None, None, None, None, None, None);
                    let mut eseen = 0u32;
                    r.object(&mut |ek, r| {
                        match ek {
                            "asset_id" => {
                                jv::mark(&mut eseen, 0, ek)?;
                                asset_id = Some(r.read_string()?);
                            }
                            "unit_id" => {
                                jv::mark(&mut eseen, 1, ek)?;
                                unit_id = r.opt_string()?;
                            }
                            "footprint_ring" => {
                                jv::mark(&mut eseen, 2, ek)?;
                                footprint_ring = Some(r.read_vec_f32_2("footprint_ring")?);
                            }
                            "z_min" => {
                                jv::mark(&mut eseen, 3, ek)?;
                                z_min = Some(r.read_f32()?);
                            }
                            "z_max" => {
                                jv::mark(&mut eseen, 4, ek)?;
                                z_max = Some(r.read_f32()?);
                            }
                            "stops" => {
                                jv::mark(&mut eseen, 5, ek)?;
                                let mut slist = Vec::new();
                                r.array(&mut |r| {
                                    let (mut floor_ordinal, mut level_id, mut z_m, mut door_sides) = (None, None, None, None);
                                    let mut sseen = 0u32;
                                    r.object(&mut |sk, r| {
                                        match sk {
                                            "floor_ordinal" => {
                                                jv::mark(&mut sseen, 0, sk)?;
                                                floor_ordinal = Some(r.read_i32()?);
                                            }
                                            "level_id" => {
                                                jv::mark(&mut sseen, 1, sk)?;
                                                level_id = r.opt_string()?;
                                            }
                                            "z_m" => {
                                                jv::mark(&mut sseen, 2, sk)?;
                                                z_m = Some(r.read_f32()?);
                                            }
                                            "door_sides" => {
                                                jv::mark(&mut sseen, 3, sk)?;
                                                door_sides = Some(r.read_vec_f32_2("door_sides")?);
                                            }
                                            _ => r.skip_value()?,
                                        }
                                        Ok(())
                                    })?;
                                    slist.push(Stop {
                                        floor_ordinal: floor_ordinal.ok_or_else(|| "missing `floor_ordinal`".to_owned())?,
                                        level_id,
                                        z_m: z_m.ok_or_else(|| "missing `z_m`".to_owned())?,
                                        door_sides: door_sides.ok_or_else(|| "missing `door_sides`".to_owned())?,
                                    });
                                    Ok(())
                                })?;
                                stops = Some(slist);
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    list.push(Elevator {
                        asset_id: asset_id.ok_or_else(|| "missing `asset_id`".to_owned())?,
                        unit_id,
                        footprint_ring: footprint_ring.ok_or_else(|| "missing `footprint_ring`".to_owned())?,
                        z_min: z_min.ok_or_else(|| "missing `z_min`".to_owned())?,
                        z_max: z_max.ok_or_else(|| "missing `z_max`".to_owned())?,
                        stops: stops.ok_or_else(|| "missing `stops`".to_owned())?,
                    });
                    Ok(())
                })?;
                elevators = Some(list);
            }
            "ramps" => {
                jv::mark(&mut seen, 5, k)?;
                let mut list = Vec::new();
                r.array(&mut |r| {
                    let (mut asset_id, mut unit_id, mut from_floor, mut to_floor, mut obb, mut z0, mut z1) = (None, None, None, None, None, None, None);
                    let (mut suppress_pos_v, mut suppress_neg_v) = (false, false);
                    let mut rseen = 0u32;
                    r.object(&mut |rk, r| {
                        match rk {
                            "asset_id" => {
                                jv::mark(&mut rseen, 0, rk)?;
                                asset_id = Some(r.read_string()?);
                            }
                            "unit_id" => {
                                jv::mark(&mut rseen, 1, rk)?;
                                unit_id = r.opt_string()?;
                            }
                            "from_floor" => {
                                jv::mark(&mut rseen, 2, rk)?;
                                from_floor = Some(r.read_i32()?);
                            }
                            "to_floor" => {
                                jv::mark(&mut rseen, 3, rk)?;
                                to_floor = Some(r.read_i32()?);
                            }
                            "obb" => {
                                jv::mark(&mut rseen, 4, rk)?;
                                obb = Some(parse_obb(r)?);
                            }
                            "z0" => {
                                jv::mark(&mut rseen, 5, rk)?;
                                z0 = Some(r.read_f32()?);
                            }
                            "z1" => {
                                jv::mark(&mut rseen, 6, rk)?;
                                z1 = Some(r.read_f32()?);
                            }
                            "suppress_pos_v" => {
                                jv::mark(&mut rseen, 7, rk)?;
                                suppress_pos_v = r.read_bool()?;
                            }
                            "suppress_neg_v" => {
                                jv::mark(&mut rseen, 8, rk)?;
                                suppress_neg_v = r.read_bool()?;
                            }
                            _ => r.skip_value()?,
                        }
                        Ok(())
                    })?;
                    list.push(Ramp {
                        asset_id: asset_id.ok_or_else(|| "missing `asset_id`".to_owned())?,
                        unit_id,
                        from_floor: from_floor.ok_or_else(|| "missing `from_floor`".to_owned())?,
                        to_floor: to_floor.ok_or_else(|| "missing `to_floor`".to_owned())?,
                        obb: obb.ok_or_else(|| "missing `obb`".to_owned())?,
                        z0: z0.ok_or_else(|| "missing `z0`".to_owned())?,
                        z1: z1.ok_or_else(|| "missing `z1`".to_owned())?,
                        suppress_pos_v,
                        suppress_neg_v,
                    });
                    Ok(())
                })?;
                ramps = Some(list);
            }
            _ => r.skip_value()?,
        }
        Ok(())
    })?;
    r.finish()?;
    Ok(CirculationSpec {
        schema_version: schema_version.ok_or_else(|| "missing `schema_version`".to_owned())?,
        coordinate_frame: coordinate_frame.ok_or_else(|| "missing `coordinate_frame`".to_owned())?,
        stairs: stairs.ok_or_else(|| "missing `stairs`".to_owned())?,
        escalators: escalators.ok_or_else(|| "missing `escalators`".to_owned())?,
        elevators: elevators.ok_or_else(|| "missing `elevators`".to_owned())?,
        ramps: ramps.ok_or_else(|| "missing `ramps`".to_owned())?,
    })
}

impl CirculationSpec {
    /// Parses and validates against the v1 schema's constraints.
    pub fn parse(entry: &str, bytes: &[u8]) -> Result<Self, SceneError> {
        let spec = parse_spec(bytes).map_err(|e| SceneError::schema(entry, e))?;
        let fail = |message: String| Err(SceneError::schema(entry, message));
        if spec.schema_version != 1 {
            return fail(format!("schema_version: expected 1, found {}", spec.schema_version));
        }
        if spec.coordinate_frame != COORDINATE_FRAME {
            return fail(format!("coordinate_frame: expected \"{COORDINATE_FRAME}\", found {:?}", spec.coordinate_frame));
        }
        let check_obb = |what: &str, id: &str, obb: &Obb, z: [f32; 2]| -> Result<(), SceneError> {
            let ok = finite2(obb.center)
                && finite2(obb.u)
                && finite2(obb.v)
                && obb.hu > 0.0
                && obb.hv > 0.0
                && obb.hu.is_finite()
                && obb.hv.is_finite()
                && finite2(z);
            if ok {
                Ok(())
            } else {
                Err(SceneError::schema(entry, format!("{what} {id:?}: obb needs finite axes and hu, hv > 0")))
            }
        };
        let check_ring = |what: &str, id: &str, ring: &[[f32; 2]]| -> Result<(), SceneError> {
            if ring.len() >= 3 && ring.iter().all(|p| finite2(*p)) {
                Ok(())
            } else {
                Err(SceneError::schema(entry, format!("{what} {id:?}: ring needs at least 3 finite vertices")))
            }
        };
        // Optional strings are `minLength: 1` too: absent is fine, `""` is not.
        let check_optional = |what: &str, id: &str, field: &str, value: &Option<String>| -> Result<(), SceneError> {
            match value.as_deref() {
                Some("") => Err(SceneError::schema(entry, format!("{what} {id:?}: {field} must not be empty when present"))),
                _ => Ok(()),
            }
        };
        for s in &spec.stairs {
            if s.asset_id.is_empty() {
                return fail("stairs: asset_id must not be empty".into());
            }
            check_optional("stairs", &s.asset_id, "unit_id", &s.unit_id)?;
            if let Some(ring) = &s.outline_ring {
                check_ring("stairs", &s.asset_id, ring)?;
            }
            for run in &s.runs {
                check_obb("stairs", &s.asset_id, &run.obb, [run.z0, run.z1])?;
                if run.steps == 0 {
                    return fail(format!("stairs {:?}: steps must be >= 1", s.asset_id));
                }
            }
            for landing in &s.landings {
                check_ring("stairs", &s.asset_id, &landing.ring)?;
                if !landing.z_m.is_finite() {
                    return fail(format!("stairs {:?}: landing z_m must be finite", s.asset_id));
                }
            }
        }
        for e in &spec.escalators {
            if e.asset_id.is_empty() {
                return fail("escalators: asset_id must not be empty".into());
            }
            check_optional("escalators", &e.asset_id, "unit_id", &e.unit_id)?;
            check_obb("escalators", &e.asset_id, &e.obb, [e.z0, e.z1])?;
            if e.upper_bridge_s_m < 0.0 || !(e.obb.hu + e.upper_bridge_s_m).is_finite() {
                return fail(format!("escalators: {} has an invalid upper_bridge_s_m", e.asset_id));
            }
        }
        for r in &spec.ramps {
            if r.asset_id.is_empty() {
                return fail("ramps: asset_id must not be empty".into());
            }
            check_optional("ramps", &r.asset_id, "unit_id", &r.unit_id)?;
            check_obb("ramps", &r.asset_id, &r.obb, [r.z0, r.z1])?;
        }
        for e in &spec.elevators {
            if e.asset_id.is_empty() {
                return fail("elevators: asset_id must not be empty".into());
            }
            check_optional("elevators", &e.asset_id, "unit_id", &e.unit_id)?;
            check_ring("elevators", &e.asset_id, &e.footprint_ring)?;
            for stop in &e.stops {
                check_optional("elevators", &e.asset_id, "stops[].level_id", &stop.level_id)?;
            }
            if e.stops.is_empty() {
                return fail(format!("elevators {:?}: at least one stop is required", e.asset_id));
            }
            if !(e.z_min.is_finite() && e.z_max.is_finite()) || e.z_min > e.z_max {
                return fail(format!("elevators {:?}: z_min must be <= z_max", e.asset_id));
            }
            if e.stops.iter().any(|s| !s.z_m.is_finite() || s.door_sides.iter().any(|d| !finite2(*d))) {
                return fail(format!("elevators {:?}: stops need finite z_m and door_sides", e.asset_id));
            }
        }
        Ok(spec)
    }

    pub fn asset_count(&self) -> usize {
        self.stairs.len() + self.escalators.len() + self.elevators.len() + self.ramps.len()
    }
}

/// Synthesised circulation, ready to upload.
#[derive(Debug, Clone, Default)]
pub struct SynthCirculation {
    pub chunks: Vec<MeshChunk>,
    /// Feature id → `asset_id`.
    pub features: FeatureTable,
    /// Stairs with `kind: "irregular"` and no runs: their geometry lives in
    /// `circulation_fallback.glb`.
    pub delegated_to_fallback: usize,
}

/// True-scale height of an elevator cab/enclosure at each stop (Arena 6).
pub const CAB_HEIGHT_M: f32 = 2.55;
/// True-scale elevator door opening height (Arena 6).
pub const DOOR_HEIGHT_M: f32 = 2.10;
/// Length of brushed-metal comb plates at each escalator boarding landing (Arena 1).
pub const ESCALATOR_COMB_M: f32 = 0.6;
const GUARD_HEIGHT_M: f32 = 0.95;
/// The rail down the middle of a wide flight: half its width, and its metallic base.
const CENTER_RAIL_HALF_M: f32 = 0.045;
const CENTER_RAIL: Srgb = Srgb(0xC2C9CE);
/// Alpha (0..=255) of translucent glass elevator hoistway shaft walls.
const HOISTWAY_GLASS_ALPHA: u8 = 84;
/// Width of the metallic pass-through collar ring around the hoistway at
/// intermediate storeys an elevator passes without stopping.
const PASSTHROUGH_RING_WIDTH_M: f32 = 0.14;

/// An OBB's horizontal frame in world space.
#[derive(Clone, Copy)]
struct Frame {
    center: [f32; 2],
    u: [f32; 2],
    v: [f32; 2],
}

impl Frame {
    fn new(obb: &Obb, flip: bool) -> Self {
        let norm = |a: [f32; 2], fallback: [f32; 2]| {
            let len = (a[0] * a[0] + a[1] * a[1]).sqrt();
            if len > 1e-6 {
                [a[0] / len, a[1] / len]
            } else {
                fallback
            }
        };
        let u = norm(obb.u, [1.0, 0.0]);
        let v = norm(obb.v, [-u[1], u[0]]);
        if flip {
            Self { center: obb.center, u: [-u[0], -u[1]], v: [-v[0], -v[1]] }
        } else {
            Self { center: obb.center, u, v }
        }
    }

    /// `center + u·a + v·b` at height `z`, mapped `(x, y, z) → (x, z, -y)`.
    fn point(&self, a: f32, b: f32, z: f32) -> Vec3 {
        let x = self.center[0] + self.u[0] * a + self.v[0] * b;
        let y = self.center[1] + self.u[1] * a + self.v[1] * b;
        vec3(x, z, -y)
    }

    fn u_world(&self) -> Vec3 {
        vec3(self.u[0], 0.0, -self.u[1])
    }

    fn v_world(&self) -> Vec3 {
        vec3(self.v[0], 0.0, -self.v[1])
    }
}

struct Synth<'a> {
    soup: TriSoup,
    floors: &'a [FloorRef],
    palette: &'a Palette,
}

impl Synth<'_> {
    fn floor_y(&self, ordinal: i32) -> Option<f32> {
        self.floors.iter().find(|f| f.ordinal == ordinal).map(|f| f.y)
    }

    fn at_or_below(&self, y: f32) -> f32 {
        self.floors.iter().rev().find(|f| f.y <= y + LEVEL_EPS).or(self.floors.first()).map_or(y, |f| f.y)
    }

    fn at_or_above(&self, y: f32) -> f32 {
        self.floors.iter().find(|f| f.y >= y - LEVEL_EPS).or(self.floors.last()).map_or(y, |f| f.y)
    }

    /// The storeys a piece spanning `z_lo..z_hi` belongs to, kept inside the
    /// asset's own `from_floor..to_floor` range.
    fn band(&self, z_lo: f32, z_hi: f32, from_floor: i32, to_floor: i32) -> Band {
        let (mut lo, mut hi) = (self.at_or_below(z_lo), self.at_or_above(z_hi));
        if let (Some(a), Some(b)) = (self.floor_y(from_floor), self.floor_y(to_floor)) {
            lo = lo.clamp(a.min(b), a.max(b));
            hi = hi.clamp(a.min(b), a.max(b));
        }
        Band { lo_y: lo, hi_y: hi.max(lo) }
    }

    /// Extrudes the strip `b0..b1` along a height profile `[(a, z)]`, from
    /// `z + bottom` to `z + top`, closing both ends.
    #[allow(clippy::too_many_arguments)]
    fn extrude(&mut self, frame: &Frame, profile: &[(f32, f32)], b0: f32, b1: f32, bottom: f32, top: f32, side: [u8; 4], lid: [u8; 4], class: MaterialClass) {
        let (u, v) = (frame.u_world(), frame.v_world());
        for (k, pair) in profile.windows(2).enumerate() {
            let ((a0, z0), (a1, z1)) = (pair[0], pair[1]);
            let p = |a: f32, b: f32, z: f32| frame.point(a, b, z);
            let slope_up = (p(a1, b0, z1 + top) - p(a0, b0, z0 + top)).cross(v).normalize_or(Vec3::UP);
            let up = if slope_up.y >= 0.0 { slope_up } else { -slope_up };
            self.soup.quad_facing(p(a0, b0, z0 + top), p(a1, b0, z1 + top), p(a1, b1, z1 + top), p(a0, b1, z0 + top), up, lid, class);
            self.soup.quad_facing(p(a0, b0, z0 + bottom), p(a1, b0, z1 + bottom), p(a1, b1, z1 + bottom), p(a0, b1, z0 + bottom), -up, side, class);
            self.soup.quad_facing(p(a0, b0, z0 + bottom), p(a1, b0, z1 + bottom), p(a1, b0, z1 + top), p(a0, b0, z0 + top), -v, side, class);
            self.soup.quad_facing(p(a0, b1, z0 + bottom), p(a1, b1, z1 + bottom), p(a1, b1, z1 + top), p(a0, b1, z0 + top), v, side, class);
            if k == 0 {
                self.soup.quad_facing(p(a0, b0, z0 + bottom), p(a0, b1, z0 + bottom), p(a0, b1, z0 + top), p(a0, b0, z0 + top), -u, side, class);
            }
            if k + 2 == profile.len() {
                self.soup.quad_facing(p(a1, b0, z1 + bottom), p(a1, b1, z1 + bottom), p(a1, b1, z1 + top), p(a1, b0, z1 + top), u, side, class);
            }
        }
    }

    /// A guard panel with a dark handrail along one edge of a profile.
    fn guard(&mut self, frame: &Frame, profile: &[(f32, f32)], b: f32, thickness: f32, panel: [u8; 4], rail: [u8; 4]) {
        let (b0, b1) = (b - thickness * 0.5, b + thickness * 0.5);
        self.extrude(frame, profile, b0, b1, 0.0, GUARD_HEIGHT_M - 0.06, panel, panel, MaterialClass::Metal);
        self.extrude(frame, profile, b0 - 0.02, b1 + 0.02, GUARD_HEIGHT_M - 0.06, GUARD_HEIGHT_M, rail, rail, MaterialClass::Metal);
    }

    fn stair_run(&mut self, run: &StairRun) {
        let p = self.palette;
        let ascending = run.z1 >= run.z0;
        let frame = Frame::new(&run.obb, !ascending);
        let (z0, z1) = if ascending { (run.z0, run.z1) } else { (run.z1, run.z0) };
        let (hu, hv) = (run.obb.hu, run.obb.hv);
        let n = run.steps.clamp(1, 400);
        let going = 2.0 * hu / n as f32;
        let rise = (z1 - z0) / n as f32;
        let (u, v) = (frame.u_world(), frame.v_world());
        let (tread, riser, side) = (p.stair.vertex(), p.stair_side.vertex(), p.stair_side.vertex());
        let soffit = |a: f32| z0 + (a + hu) / (2.0 * hu) * (z1 - z0) - 0.22;
        for i in 0..n {
            let (a0, a1) = (-hu + going * i as f32, -hu + going * (i + 1) as f32);
            let (y_lo, y_hi) = (z0 + rise * i as f32, z0 + rise * (i + 1) as f32);
            let q = |a: f32, b: f32, z: f32| frame.point(a, b, z);
            self.soup.quad_facing(q(a0, -hv, y_hi), q(a1, -hv, y_hi), q(a1, hv, y_hi), q(a0, hv, y_hi), Vec3::UP, tread, MaterialClass::Matte);
            self.soup.quad_facing(q(a0, -hv, y_lo), q(a0, hv, y_lo), q(a0, hv, y_hi), q(a0, -hv, y_hi), -u, riser, MaterialClass::Matte);
            for (b, facing) in [(-hv, -v), (hv, v)] {
                self.soup.quad_facing(q(a0, b, soffit(a0)), q(a1, b, soffit(a1)), q(a1, b, y_hi), q(a0, b, y_hi), facing, side, MaterialClass::Matte);
            }
        }
        let q = |a: f32, b: f32, z: f32| frame.point(a, b, z);
        self.soup.quad_facing(
            q(-hu, -hv, soffit(-hu)),
            q(hu, -hv, soffit(hu)),
            q(hu, hv, soffit(hu)),
            q(-hu, hv, soffit(-hu)),
            -Vec3::UP,
            side,
            MaterialClass::Matte,
        );
        self.soup.quad_facing(q(hu, -hv, soffit(hu)), q(hu, hv, soffit(hu)), q(hu, hv, z1), q(hu, -hv, z1), u, side, MaterialClass::Matte);

        // Guards follow the nosing line.
        let nosing = [(-hu, z0 + rise), (hu, z1 + rise.min(0.2))];
        let (panel, rail) = (p.rail.vertex(), p.handrail.vertex());
        if !run.suppress_pos_v {
            self.guard(&frame, &nosing, if ascending { hv - 0.04 } else { -(hv - 0.04) }, 0.06, panel, rail);
        }
        if !run.suppress_neg_v {
            self.guard(&frame, &nosing, if ascending { -(hv - 0.04) } else { hv - 0.04 }, 0.06, panel, rail);
        }
        if run.has_center_rail {
            // 9 cm of brushed metal: a 6 cm dark rail aliased into a jagged black line down a wide flight.
            let metal = CENTER_RAIL.vertex();
            self.extrude(&frame, &nosing, -CENTER_RAIL_HALF_M, CENTER_RAIL_HALF_M, GUARD_HEIGHT_M - 0.12, GUARD_HEIGHT_M, metal, metal, MaterialClass::Metal);
        }
    }

    fn stair(&mut self, stair: &Stair) -> bool {
        // The fallback mesh already includes the irregular stair's upper landing.
        if stair.runs.is_empty() && (stair.kind == StairKind::Irregular || stair.landings.is_empty()) {
            return false;
        }
        for run in &stair.runs {
            let band = self.band(run.z0.min(run.z1), run.z0.max(run.z1), stair.from_floor, stair.to_floor);
            self.soup.set_group(Layer::Opaque, Some(band));
            self.stair_run(run);
        }
        let p = self.palette;
        for landing in &stair.landings {
            let band = self.band(landing.z_m, landing.z_m, stair.from_floor, stair.to_floor);
            self.soup.set_group(Layer::Opaque, Some(band));
            let ring: Vec<[f32; 2]> = landing.ring.iter().map(|q| [q[0], -q[1]]).collect();
            self.soup.prism(&ring, landing.z_m - 0.22, landing.z_m, p.stair_side.vertex(), p.stair.vertex(), MaterialClass::Matte);
        }
        true
    }

    fn escalator(&mut self, e: &Escalator) {
        let p = self.palette;
        let band = self.band(e.z0.min(e.z1), e.z0.max(e.z1), e.from_floor, e.to_floor);
        self.soup.set_group(Layer::Opaque, Some(band));
        let frame = Frame::new(&e.obb, false);
        let (hu, hv) = (e.obb.hu, e.obb.hv);
        let flat = 1.2f32.min(hu * 0.3);
        // Only extend the upper deck. The incline and comb plates stay on the truss.
        let profile = [(-hu, e.z0), (-hu + flat, e.z0), (hu - flat, e.z1), (hu + e.upper_bridge_s_m, e.z1)];
        let wall = 0.14f32.min(hv * 0.3);
        // Truss with the dark step band on top.
        self.extrude(&frame, &profile, -hv, hv, -0.5, 0.0, p.escalator_side.vertex(), p.escalator_tread.vertex(), MaterialClass::Metal);
        // 0.6 m brushed-metal comb plates at both boarding landings (Arena 1).
        let comb = ESCALATOR_COMB_M.min(flat * 0.85);
        let (inner_b0, inner_b1) = (-hv + wall, hv - wall);
        if comb > 0.05 && inner_b1 > inner_b0 + 0.05 {
            let comb_metal = p.rail.vertex();
            self.extrude(&frame, &[(-hu, e.z0), (-hu + comb, e.z0)], inner_b0, inner_b1, 0.002, 0.018, comb_metal, comb_metal, MaterialClass::Metal);
            self.extrude(&frame, &[(hu - comb, e.z1), (hu, e.z1)], inner_b0, inner_b1, 0.002, 0.018, comb_metal, comb_metal, MaterialClass::Metal);
        }
        for (suppressed, sign) in [(e.suppress_pos_v, 1.0f32), (e.suppress_neg_v, -1.0)] {
            if suppressed {
                continue;
            }
            let (b0, b1) = if sign > 0.0 { (hv - wall, hv) } else { (-hv, -hv + wall) };
            self.extrude(&frame, &profile, b0, b1, 0.0, GUARD_HEIGHT_M - 0.07, p.escalator_side.vertex(), p.escalator_side.vertex(), MaterialClass::Matte);
            self.extrude(
                &frame,
                &profile,
                b0 - 0.015,
                b1 + 0.015,
                GUARD_HEIGHT_M - 0.07,
                GUARD_HEIGHT_M,
                p.handrail.vertex(),
                p.handrail.vertex(),
                MaterialClass::Metal,
            );
        }
    }

    fn ramp(&mut self, r: &Ramp) {
        let p = self.palette;
        let band = self.band(r.z0.min(r.z1), r.z0.max(r.z1), r.from_floor, r.to_floor);
        self.soup.set_group(Layer::Opaque, Some(band));
        let frame = Frame::new(&r.obb, false);
        let (hu, hv) = (r.obb.hu, r.obb.hv);
        let profile = [(-hu, r.z0), (hu, r.z1)];
        self.extrude(&frame, &profile, -hv, hv, -0.2, 0.0, p.stair_side.vertex(), p.zone_free.vertex(), MaterialClass::Matte);
        if !r.suppress_pos_v {
            self.guard(&frame, &profile, hv - 0.04, 0.06, p.rail.vertex(), p.handrail.vertex());
        }
        if !r.suppress_neg_v {
            self.guard(&frame, &profile, -(hv - 0.04), 0.06, p.rail.vertex(), p.handrail.vertex());
        }
    }

    /// True-scale `2.55 m` cab/enclosure + `2.10 m` doors + teal lift cap at
    /// every stop (`Band::storey`), crisp intermediate floor pass-through rings
    /// where the shaft passes without stopping (`Band::storey`), and a
    /// translucent glass hoistway shaft spanning between floors (`Layer::Glass`,
    /// multi-storey `Band`) so the vertical blue route line and teal caps stay
    /// legible at every `k ∈ [1.0, 2.2]` (Arena 6).
    fn elevator(&mut self, e: &Elevator) {
        let p = self.palette;
        let ring: Vec<[f32; 2]> = e.footprint_ring.iter().map(|q| [q[0], -q[1]]).collect();
        let centroid = {
            let n = ring.len() as f32;
            let s = ring.iter().fold([0.0f32; 2], |acc, q| [acc[0] + q[0], acc[1] + q[1]]);
            [s[0] / n, s[1] / n]
        };
        let mut stops: Vec<&Stop> = e.stops.iter().collect();
        knz_core::sort::insertion_sort_by(&mut stops, |a, b| a.z_m.total_cmp(&b.z_m));
        let (first, last) = (stops[0].z_m, stops[stops.len() - 1].z_m);

        // Slice boundaries: every stop, plus every floor the shaft passes without stopping.
        let mut cuts: Vec<f32> = stops.iter().map(|s| s.z_m).collect();
        cuts.extend(self.floors.iter().map(|f| f.y).filter(|&y| y > first + LEVEL_EPS && y < last - LEVEL_EPS));
        knz_core::sort::shell_sort_by(&mut cuts, f32::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() <= LEVEL_EPS);

        // Orient the footprint ring clockwise seen from +Y so side faces point outwards.
        let n = ring.len();
        let area: f32 = (0..n).map(|i| ring[i][0] * ring[(i + 1) % n][1] - ring[(i + 1) % n][0] * ring[i][1]).sum();
        let oriented: Vec<[f32; 2]> = if area < 0.0 { ring.iter().rev().copied().collect() } else { ring.clone() };
        // Slightly inset glass hoistway so it never z-fights with the true-scale cab or pass-through collar.
        let glass_ring: Vec<[f32; 2]> = oriented
            .iter()
            .map(|q| {
                let (dx, dz) = (q[0] - centroid[0], q[1] - centroid[1]);
                let len = dx.hypot(dz).max(1e-4);
                let shrink = (len - 0.02).max(len * 0.85) / len;
                [centroid[0] + dx * shrink, centroid[1] + dz * shrink]
            })
            .collect();

        for (i, &base) in cuts.iter().enumerate() {
            let stop = stops.iter().find(|s| (s.z_m - base).abs() <= LEVEL_EPS);
            let storey = stop.and_then(|s| self.floor_y(s.floor_ordinal)).unwrap_or_else(|| self.at_or_below(base));

            if let Some(stop) = stop {
                // True-scale 2.55 m cab/enclosure, never vertically stretched on explode.
                let cab_top = base + CAB_HEIGHT_M;
                let cab_bottom = if i == 0 { e.z_min.min(base).max(base - 0.4) } else { base };
                self.soup.set_group(Layer::Opaque, Some(Band::storey(storey)));
                self.soup.prism(&oriented, cab_bottom, cab_top, p.shaft.vertex(), p.shaft_cap_base.vertex(), MaterialClass::Matte);

                // In-service teal lift cap on top of the true-scale 2.55 m cab.
                let inset: Vec<[f32; 2]> =
                    oriented.iter().map(|q| [centroid[0] + (q[0] - centroid[0]) * 0.62, centroid[1] + (q[1] - centroid[1]) * 0.62]).collect();
                self.soup.prism(&inset, cab_top, cab_top + 0.06, p.shaft_cap.vertex(), p.shaft_cap.vertex(), MaterialClass::Matte);

                for side in &stop.door_sides {
                    self.door(&oriented, centroid, [side[0], -side[1]], base);
                }
            } else {
                // Intermediate floor the elevator passes without stopping: crisp open pass-through ring collar.
                self.soup.set_group(Layer::Opaque, Some(Band::storey(storey)));
                self.pass_through_ring(&oriented, centroid, base);
            }

            // Translucent glass hoistway shaft connecting consecutive storeys (stretches with explode `k`).
            if let Some(&next_base) = cuts.get(i + 1) {
                let next_stop = stops.iter().find(|s| (s.z_m - next_base).abs() <= LEVEL_EPS);
                let next_storey = next_stop.and_then(|s| self.floor_y(s.floor_ordinal)).unwrap_or_else(|| self.at_or_below(next_base));
                let shaft_band = Band { lo_y: storey.min(next_storey), hi_y: storey.max(next_storey) };
                self.soup.set_group(Layer::Glass, Some(shaft_band));
                let glass_col = p.glass.vertex_alpha(HOISTWAY_GLASS_ALPHA);
                for edge in 0..n {
                    let (a, b) = (glass_ring[edge], glass_ring[(edge + 1) % n]);
                    self.soup.quad(
                        vec3(b[0], base, b[1]),
                        vec3(a[0], base, a[1]),
                        vec3(a[0], next_base, a[1]),
                        vec3(b[0], next_base, b[1]),
                        glass_col,
                        MaterialClass::Glass,
                    );
                }
            }
        }
    }

    /// A crisp open collar ring hugging the hoistway at an intermediate storey
    /// the elevator passes without stopping, keeping the shaft and vertical
    /// route line clearly visible through the slab.
    fn pass_through_ring(&mut self, ring: &[[f32; 2]], centroid: [f32; 2], base: f32) {
        let p = self.palette;
        let n = ring.len();
        if n < 3 {
            return;
        }
        let outer: Vec<[f32; 2]> = ring
            .iter()
            .map(|q| {
                let (dx, dz) = (q[0] - centroid[0], q[1] - centroid[1]);
                let len = dx.hypot(dz).max(1e-4);
                [q[0] + dx / len * PASSTHROUGH_RING_WIDTH_M, q[1] + dz / len * PASSTHROUGH_RING_WIDTH_M]
            })
            .collect();
        let (y0, y1) = (base - 0.08, base + 0.16);
        let side = p.shaft_reveal.vertex();
        let top = p.shaft_cap_base.vertex();
        for i in 0..n {
            let j = (i + 1) % n;
            let (ia, ib) = (ring[i], ring[j]);
            let (oa, ob) = (outer[i], outer[j]);
            // Top face of the collar strip.
            self.soup.quad_facing(
                vec3(ia[0], y1, ia[1]),
                vec3(oa[0], y1, oa[1]),
                vec3(ob[0], y1, ob[1]),
                vec3(ib[0], y1, ib[1]),
                Vec3::UP,
                top,
                MaterialClass::Metal,
            );
            // Bottom face of the collar strip.
            self.soup.quad_facing(
                vec3(ia[0], y0, ia[1]),
                vec3(ib[0], y0, ib[1]),
                vec3(ob[0], y0, ob[1]),
                vec3(oa[0], y0, oa[1]),
                -Vec3::UP,
                side,
                MaterialClass::Metal,
            );
            // Outer rim facing outwards.
            self.soup.quad(vec3(ob[0], y0, ob[1]), vec3(oa[0], y0, oa[1]), vec3(oa[0], y1, oa[1]), vec3(ob[0], y1, ob[1]), side, MaterialClass::Metal);
            // Inner rim facing inwards towards the shaft opening.
            self.soup.quad(vec3(ia[0], y0, ia[1]), vec3(ib[0], y0, ib[1]), vec3(ib[0], y1, ib[1]), vec3(ia[0], y1, ia[1]), side, MaterialClass::Metal);
        }
    }

    /// A door on the footprint edge that faces `outward` (world `x, z`).
    fn door(&mut self, ring: &[[f32; 2]], centroid: [f32; 2], outward: [f32; 2], base: f32) {
        let p = self.palette;
        let n = ring.len();
        let mut best: Option<(f32, usize, [f32; 2])> = None;
        for i in 0..n {
            let (a, b) = (ring[i], ring[(i + 1) % n]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let len = (dx * dx + dz * dz).sqrt();
            if len < 0.3 {
                continue;
            }
            let mut normal = [dz / len, -dx / len];
            let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
            if normal[0] * (mid[0] - centroid[0]) + normal[1] * (mid[1] - centroid[1]) < 0.0 {
                normal = [-normal[0], -normal[1]];
            }
            let score = normal[0] * outward[0] + normal[1] * outward[1];
            if best.is_none_or(|(s, ..)| score > s) {
                best = Some((score, i, normal));
            }
        }
        let Some((score, i, normal)) = best else { return };
        if score < 0.3 {
            return;
        }
        let (a, b) = (ring[i], ring[(i + 1) % n]);
        let len = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
        let along = [(b[0] - a[0]) / len, (b[1] - a[1]) / len];
        let mid = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
        let facing = vec3(normal[0], 0.0, normal[1]);
        let mut panel = |half: f32, height: f32, lift: f32, color: [u8; 4]| {
            let at = |s: f32, y: f32| vec3(mid[0] + along[0] * s + normal[0] * lift, base + y, mid[1] + along[1] * s + normal[1] * lift);
            self.soup.quad_facing(at(-half, 0.0), at(half, 0.0), at(half, height), at(-half, height), facing, color, MaterialClass::Metal);
        };
        let half = (len * 0.32).min(0.65);
        panel(half + 0.09, DOOR_HEIGHT_M + 0.15, 0.025, p.shaft_reveal.vertex());
        panel(half, DOOR_HEIGHT_M, 0.05, p.shaft_door.vertex());
    }
}

/// Builds the circulation massing. `floors` must be sorted bottom-up.
pub fn synthesize(spec: &CirculationSpec, floors: &[FloorRef], palette: &Palette) -> SynthCirculation {
    let mut synth = Synth { soup: TriSoup::new(), floors, palette };
    let mut features = FeatureTable::default();
    let mut delegated = 0usize;
    let next = |features: &mut FeatureTable, id: &str, kind: FeatureKind| -> u16 {
        features.ids.push(id.into());
        features.kinds.push(kind);
        ((features.ids.len() - 1).min(usize::from(NO_FEATURE) - 1)) as u16
    };
    for stair in &spec.stairs {
        synth.soup.feature = next(&mut features, &stair.asset_id, FeatureKind::Flight);
        if !synth.stair(stair) {
            delegated += 1;
        }
    }
    for escalator in &spec.escalators {
        synth.soup.feature = next(&mut features, &escalator.asset_id, FeatureKind::Flight);
        synth.escalator(escalator);
    }
    for ramp in &spec.ramps {
        synth.soup.feature = next(&mut features, &ramp.asset_id, FeatureKind::Flight);
        synth.ramp(ramp);
    }
    for elevator in &spec.elevators {
        synth.soup.feature = next(&mut features, &elevator.asset_id, FeatureKind::Shaft);
        synth.elevator(elevator);
    }
    SynthCirculation { chunks: synth.soup.into_chunks(), features, delegated_to_fallback: delegated }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Aabb;

    fn floors() -> Vec<FloorRef> {
        vec![FloorRef { ordinal: -1, y: -5.0 }, FloorRef { ordinal: 0, y: 0.0 }, FloorRef { ordinal: 1, y: 5.0 }, FloorRef { ordinal: 2, y: 10.0 }]
    }

    fn spec(json: serde_json::Value) -> CirculationSpec {
        CirculationSpec::parse("3d/circulation_spec.json", &serde_json::to_vec(&json).unwrap()).unwrap()
    }

    fn empty() -> serde_json::Value {
        serde_json::json!({ "schema_version": 1, "coordinate_frame": "local_z_up_m", "stairs": [], "escalators": [], "elevators": [], "ramps": [] })
    }

    fn bounds_of(chunks: &[MeshChunk], band: impl Fn(&Band) -> bool) -> Aabb {
        let mut out = Aabb::EMPTY;
        for chunk in chunks {
            for g in chunk.groups.iter().filter(|g| g.band.as_ref().is_some_and(&band)) {
                for &i in &chunk.indices[g.start as usize..(g.start + g.count) as usize] {
                    out.grow(chunk.world_position(usize::from(i)));
                }
            }
        }
        out
    }

    #[test]
    fn rejects_schema_violations() {
        let parse = |v: serde_json::Value| CirculationSpec::parse("spec", &serde_json::to_vec(&v).unwrap());
        let mut wrong_frame = empty();
        wrong_frame["coordinate_frame"] = "gltf_y_up_m".into();
        assert!(matches!(parse(wrong_frame), Err(SceneError::Schema { .. })));
        let mut wrong_version = empty();
        wrong_version["schema_version"] = 2.into();
        assert!(parse(wrong_version).is_err());
        let mut no_stops = empty();
        no_stops["elevators"] = serde_json::json!([{ "asset_id": "ev", "footprint_ring": [[0, 0], [2, 0], [2, 2]], "z_min": 0, "z_max": 5, "stops": [] }]);
        assert!(parse(no_stops).is_err());
        let mut flat_obb = empty();
        flat_obb["ramps"] = serde_json::json!([{ "asset_id": "r", "from_floor": 0, "to_floor": 1, "obb": { "center": [0, 0], "u": [1, 0], "v": [0, 1], "hu": 0, "hv": 1 }, "z0": 0, "z1": 1 }]);
        assert!(parse(flat_obb).is_err());
        let mut missing = empty();
        missing.as_object_mut().unwrap().remove("ramps");
        assert!(parse(missing).is_err());
        let mut wrong_type = empty();
        wrong_type["schema_version"] = "1".into();
        assert!(parse(wrong_type).is_err());
    }

    #[test]
    fn manual_parser_matches_serde_deserialize_on_full_spec() {
        let doc = serde_json::json!({
            "schema_version": 1,
            "coordinate_frame": COORDINATE_FRAME,
            "stairs": [{
                "asset_id": "st-1",
                "unit_id": "u-st",
                "kind": "u",
                "from_floor": 0,
                "to_floor": 1,
                "runs": [{
                    "obb": { "center": [1.0, 2.0], "u": [1.0, 0.0], "v": [0.0, 1.0], "hu": 3.0, "hv": 1.2 },
                    "z0": 0.0,
                    "z1": 4.5,
                    "steps": 18,
                    "has_center_rail": true
                }],
                "landings": [{ "ring": [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]], "z_m": 2.25, "branch_floor": null }],
                "outline_ring": null
            }],
            "escalators": [{
                "asset_id": "esc-1",
                "from_floor": 0,
                "to_floor": 1,
                "obb": { "center": [5.0, 0.0], "u": [1.0, 0.0], "v": [0.0, 1.0], "hu": 4.0, "hv": 0.8 },
                "z0": 0.0,
                "z1": 4.5,
                "direction": "reversible",
                "upper_bridge_s_m": 0.5,
                "suppress_pos_v": true
            }],
            "elevators": [{
                "asset_id": "ev-1",
                "footprint_ring": [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0]],
                "z_min": 0.0,
                "z_max": 4.5,
                "stops": [{ "floor_ordinal": 0, "level_id": "1f", "z_m": 0.0, "door_sides": [[1.0, 0.0]] }]
            }],
            "ramps": [{
                "asset_id": "rmp-1",
                "from_floor": 0,
                "to_floor": 1,
                "obb": { "center": [9.0, 0.0], "u": [1.0, 0.0], "v": [0.0, 1.0], "hu": 5.0, "hv": 1.0 },
                "z0": 0.0,
                "z1": 1.0,
                "suppress_neg_v": true
            }]
        });
        let bytes = serde_json::to_vec(&doc).unwrap();
        let manual = CirculationSpec::parse("spec", &bytes).unwrap();
        let derived: CirculationSpec = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(format!("{manual:?}"), format!("{derived:?}"));
    }

    #[test]
    fn rejects_malformed_outline_rings_and_empty_optional_strings() {
        let parse = |v: serde_json::Value| CirculationSpec::parse("spec", &serde_json::to_vec(&v).unwrap());
        let rejected = |v: serde_json::Value, needle: &str| match parse(v) {
            Err(SceneError::Schema { message, .. }) => assert!(message.contains(needle), "{message}"),
            other => panic!("expected a schema error naming {needle}, got {other:?}"),
        };
        let obb = serde_json::json!({ "center": [0, 0], "u": [1, 0], "v": [0, 1], "hu": 3, "hv": 1 });
        let stair = serde_json::json!({ "asset_id": "st", "unit_id": "unit-st", "kind": "irregular", "from_floor": 0, "to_floor": 1, "runs": [], "landings": [], "outline_ring": [[0, 0], [1, 0], [1, 1]] });
        let escalator =
            serde_json::json!({ "asset_id": "esc", "unit_id": "unit-esc", "from_floor": 0, "to_floor": 1, "obb": obb, "z0": 0, "z1": 5, "direction": "up" });
        let ramp = serde_json::json!({ "asset_id": "ramp", "unit_id": "unit-ramp", "from_floor": 0, "to_floor": 1, "obb": obb, "z0": 0, "z1": 1 });
        let elevator = serde_json::json!({ "asset_id": "ev", "unit_id": "unit-ev", "footprint_ring": [[0, 0], [2, 0], [2, 2]], "z_min": 0, "z_max": 5, "stops": [{ "floor_ordinal": 0, "level_id": "level-1f", "z_m": 0, "door_sides": [] }] });
        let with = |key: &str, item: &serde_json::Value| {
            let mut json = empty();
            json[key] = serde_json::json!([item]);
            json
        };
        let all = [("stairs", &stair), ("escalators", &escalator), ("ramps", &ramp), ("elevators", &elevator)];
        for (key, item) in all {
            assert!(parse(with(key, item)).is_ok(), "{key}");
            let mut unnamed = item.clone();
            unnamed["unit_id"] = "".into();
            rejected(with(key, &unnamed), "unit_id");
            // Leaving the optional string out altogether stays valid.
            unnamed.as_object_mut().unwrap().remove("unit_id");
            assert!(parse(with(key, &unnamed)).is_ok(), "{key}");
        }
        let mut stop = elevator.clone();
        stop["stops"][0]["level_id"] = "".into();
        rejected(with("elevators", &stop), "level_id");

        for ring in [serde_json::json!([[0, 0], [1, 0]]), serde_json::json!([]), serde_json::json!([[0, 0], [1, 0], [1.0e39, 1]])] {
            let mut open = stair.clone();
            open["outline_ring"] = ring;
            rejected(with("stairs", &open), "ring");
        }
        let mut no_outline = stair;
        no_outline.as_object_mut().unwrap().remove("outline_ring");
        assert!(parse(with("stairs", &no_outline)).is_ok());
    }

    #[test]
    fn local_z_up_maps_to_x_z_minus_y() {
        // A ramp running north (+y) from z = 0 to z = 5 must rise towards world -Z.
        let mut json = empty();
        json["ramps"] = serde_json::json!([{ "asset_id": "ramp-n", "from_floor": 0, "to_floor": 1, "obb": { "center": [10, 20], "u": [0, 1], "v": [-1, 0], "hu": 6, "hv": 1 }, "z0": 0, "z1": 5, "suppress_pos_v": true, "suppress_neg_v": true }]);
        let synth = synthesize(&spec(json), &floors(), &Palette::STA_NAVI);
        let all = bounds_of(&synth.chunks, |_| true);
        assert!((all.min.x - 9.0).abs() < 0.05 && (all.max.x - 11.0).abs() < 0.05, "{all:?}");
        assert!((all.min.z + 26.0).abs() < 0.05 && (all.max.z + 14.0).abs() < 0.05, "{all:?}");
        assert!((all.max.y - 5.0).abs() < 0.05);
        // The high end is the north end.
        let chunk = &synth.chunks[0];
        let top = (0..chunk.vertices.len()).map(|i| chunk.world_position(i)).filter(|p| p.y > 4.9).map(|p| p.z).fold(f32::INFINITY, f32::min);
        assert!(top < -25.9);
    }

    #[test]
    fn multi_floor_stair_assembly_splits_per_floor() {
        // 1F → 3F through a branch landing on 2F: the lower flight must survive a cut at 2F.
        let run = |cy: f64, z0: f64, z1: f64| serde_json::json!({ "obb": { "center": [0.0, cy], "u": [0, 1], "v": [1, 0], "hu": 3.0, "hv": 1.0 }, "z0": z0, "z1": z1, "steps": 16 });
        let mut json = empty();
        json["stairs"] = serde_json::json!([{
            "asset_id": "stair-a", "kind": "assembly", "from_floor": 0, "to_floor": 2,
            "runs": [run(0.0, 0.0, 5.0), run(8.0, 5.0, 10.0)],
            "landings": [{ "ring": [[-1, 3], [1, 3], [1, 5], [-1, 5]], "z_m": 5.0, "branch_floor": 1 }]
        }]);
        let synth = synthesize(&spec(json), &floors(), &Palette::STA_NAVI);
        let bands: Vec<Band> = synth.chunks.iter().flat_map(|c| c.groups.iter().filter_map(|g| g.band)).collect();
        assert!(
            bands.contains(&Band { lo_y: 0.0, hi_y: 5.0 }) && bands.contains(&Band { lo_y: 5.0, hi_y: 10.0 }) && bands.contains(&Band::storey(5.0)),
            "{bands:?}"
        );
        // Cut at 2F (y = 5): lower flight and landing stay, upper flight goes.
        let visible = bounds_of(&synth.chunks, |b| b.visible_in_cutaway(5.0));
        assert!(visible.max.y < 5.0 + GUARD_HEIGHT_M + 0.3 && visible.min.y > -0.5, "{visible:?}");
        let hidden = bounds_of(&synth.chunks, |b| !b.visible_in_cutaway(5.0));
        assert!(hidden.min.y > 4.5);
        assert_eq!(synth.features.id(0), Some("stair-a"));
    }

    #[test]
    fn elevator_slices_per_storey_including_passed_floors() {
        // Stops on B1F and 2F only; passes 1F without stopping.
        let mut json = empty();
        json["elevators"] = serde_json::json!([{
            "asset_id": "ev-x", "footprint_ring": [[0, 0], [2.4, 0], [2.4, 2.4], [0, 2.4]], "z_min": -6.0, "z_max": 13.0,
            "stops": [
                { "floor_ordinal": 1, "z_m": 5.0, "door_sides": [[0, -1]] },
                { "floor_ordinal": -1, "z_m": -5.0, "door_sides": [[0, -1], [0, 1]] }
            ]
        }]);
        let synth = synthesize(&spec(json), &floors(), &Palette::STA_NAVI);
        let mut storeys: Vec<f32> = synth.chunks.iter().flat_map(|c| c.groups.iter().filter_map(|g| g.band)).map(|b| b.lo_y).collect();
        storeys.sort_by(f32::total_cmp);
        storeys.dedup();
        assert_eq!(storeys, vec![-5.0, 0.0, 5.0]);
        // Glass hoistway shaft spans between consecutive storeys (B1F..1F and 1F..2F).
        let glass_bands: Vec<Band> = synth.chunks.iter().flat_map(|c| c.groups.iter().filter(|g| g.layer == Layer::Glass).filter_map(|g| g.band)).collect();
        assert!(glass_bands.contains(&Band { lo_y: -5.0, hi_y: 0.0 }) && glass_bands.contains(&Band { lo_y: 0.0, hi_y: 5.0 }), "{glass_bands:?}");
        // Cut at 1F: B1F true-scale cab (-5..-2.45), B1F..1F glass shaft (-5..0), and 1F pass-through ring (-0.08..0.16).
        let visible = bounds_of(&synth.chunks, |b| b.visible_in_cutaway(0.0));
        assert!(visible.max.y < 0.25 && visible.min.y <= -5.0, "{visible:?}");
        // True-scale 2.55 m cab + 0.06 m teal cap on 2F (5.0..7.61).
        let f2_cab = bounds_of(&synth.chunks, |b| *b == Band::storey(5.0));
        assert!((f2_cab.max.y - (5.0 + CAB_HEIGHT_M + 0.06)).abs() < 0.05, "{f2_cab:?}");
        // Plan at 1F shows the 1F pass-through ring and touching glass hoistway spans.
        let plan = bounds_of(&synth.chunks, |b| b.touches(0.0));
        assert!(plan.min.y >= -5.1 && plan.max.y <= 5.1, "{plan:?}");
    }

    #[test]
    fn prism_faces_point_outwards() {
        let mut json = empty();
        json["elevators"] = serde_json::json!([{ "asset_id": "ev", "footprint_ring": [[0, 0], [0, 2], [2, 2], [2, 0]], "z_min": 0.0, "z_max": 3.0, "stops": [{ "floor_ordinal": 0, "z_m": 0.0, "door_sides": [] }] }]);
        let mut synth = Synth { soup: TriSoup::new(), floors: &floors(), palette: &Palette::STA_NAVI };
        let parsed = spec(json);
        synth.elevator(&parsed.elevators[0]);
        // The shaft body (not the roof inset sitting on top of it).
        let center = vec3(1.0, 1.5, -1.0);
        let body = synth.soup.vertices.iter().filter(|v| v.position.y < 3.01 && v.color != Palette::STA_NAVI.shaft_cap.vertex());
        assert!(body.clone().count() >= 24);
        assert!(body.clone().all(|v| v.normal.dot(v.position - center) > 1e-3), "a shaft face points inwards");
    }

    #[test]
    fn escalator_upper_bridge_extends_the_flat_end_without_moving_the_incline() {
        let mut json = empty();
        json["escalators"] = serde_json::json!([{
            "asset_id": "north", "direction": "down", "from_floor": 0, "to_floor": 1,
            "obb": { "center": [10, 20], "u": [0, 1], "v": [-1, 0], "hu": 6, "hv": 1 }, "z0": 0, "z1": 5
        }]);
        let draw = |data| synthesize(&spec(data), &floors(), &Palette::STA_NAVI);
        let base = draw(json.clone());
        json["escalators"][0]["upper_bridge_s_m"] = 2.25.into();
        let extended = draw(json.clone());
        let bounds = bounds_of(&extended.chunks, |_| true);
        // North is -Z in the renderer. Travel direction does not rotate the truss.
        assert!((bounds.min.z + 28.25).abs() < 0.01 && (bounds.max.z + 14.0).abs() < 0.01, "{bounds:?}");
        let positions =
            |mesh: &SynthCirculation| mesh.chunks.iter().flat_map(|chunk| (0..chunk.vertices.len()).map(|i| chunk.world_position(i))).collect::<Vec<_>>();
        let vertices = positions(&extended);
        for y in [5.0, 5.0 + GUARD_HEIGHT_M] {
            assert!(vertices.iter().any(|p| (p.z + 28.25).abs() < 0.01 && (p.y - y).abs() < 0.01));
        }
        // The upper incline break and original boarding plate remain in place.
        for (z, y) in [(-24.8, 5.0), (-26.0, 5.018)] {
            assert!(vertices.iter().any(|p| (p.z - z).abs() < 0.01 && (p.y - y).abs() < 0.01));
        }
        json["escalators"][0]["upper_bridge_s_m"] = 0.into();
        assert_eq!(positions(&base), positions(&draw(json)));
    }

    #[test]
    fn invalid_escalator_extension_is_rejected() {
        let mut json = empty();
        json["escalators"] = serde_json::json!([{
            "asset_id": "flight", "direction": "up", "from_floor": 0, "to_floor": 1,
            "obb": { "center": [0, 0], "u": [1, 0], "v": [0, 1], "hu": 5, "hv": 1 },
            "z0": 0, "z1": 5, "upper_bridge_s_m": -1
        }]);
        assert!(CirculationSpec::parse("spec", &serde_json::to_vec(&json).unwrap()).is_err());
    }

    #[test]
    fn irregular_bridge_is_already_in_the_fallback_mesh() {
        let mut json = empty();
        json["stairs"] = serde_json::json!([{
            "asset_id": "odd", "kind": "irregular", "from_floor": 0, "to_floor": 1, "runs": [],
            "landings": [{ "ring": [[0, 4], [2, 4], [2, 6], [0, 6]], "z_m": 5.0, "branch_floor": 1 }]
        }]);
        let synth = synthesize(&spec(json), &floors(), &Palette::STA_NAVI);
        assert_eq!(synth.delegated_to_fallback, 1);
        assert!(synth.chunks.is_empty());
    }

    #[test]
    fn irregular_stairs_delegate_to_the_fallback_glb() {
        let mut json = empty();
        json["stairs"] = serde_json::json!([{ "asset_id": "odd", "kind": "irregular", "from_floor": 0, "to_floor": 1, "runs": [], "landings": [], "outline_ring": [[0, 0], [1, 0], [1, 1]] }]);
        let synth = synthesize(&spec(json), &floors(), &Palette::STA_NAVI);
        assert_eq!(synth.delegated_to_fallback, 1);
        assert!(synth.chunks.is_empty());
    }
}
