//! Map-side wire adapter. No dependency on the optional transit engine.
use super::*;
use knz_core::world::PointE7;
use knz_scene::rail::{RailCar, RailFrame, Track, TrainDot};

fn bad() -> ApiError {
    invalid("invalid rail frame")
}
fn number(v: &Value) -> Result<f32, ApiError> {
    v.as_f64().map(|n| n as f32).filter(|n| n.is_finite()).ok_or_else(bad)
}
fn integer(v: &Value) -> Result<i32, ApiError> {
    v.as_i64().and_then(|n| n.try_into().ok()).ok_or_else(bad)
}

impl Map {
    /// Takes `transit.frame` verbatim; world-only updates need no station.
    pub fn set_rail_frame(&mut self, payload: &[u8]) -> Result<bool, ApiError> {
        let f: Value = serde_json::from_slice(payload).map_err(|_| bad())?;
        let mut tracks = Vec::new();
        let station = &f["station"];
        let frame = if station.is_null() {
            None
        } else {
            let levels = self.package.as_ref().ok_or_else(no_station)?.levels();
            let level = |c: &Value| levels.index_of(c["level_id"].as_str()?);
            let mut cars = Vec::new();
            for c in station["cars"].as_array().ok_or_else(bad)? {
                let p = &c["pos"];
                let length_scale = number(&c["length_scale"])?;
                if length_scale <= 0. {
                    return Err(bad());
                }
                cars.push(RailCar {
                    express: c["express"].as_bool().ok_or_else(bad)?,
                    highlight: c["highlight"].as_bool().ok_or_else(bad)?,
                    level: level(c).ok_or_else(bad)?,
                    pos: [number(&p[0])?, number(&p[1])?, number(&p[2])?],
                    yaw: number(&c["yaw"])?,
                    length_scale,
                });
            }
            if let Some(list) = station["tracks"].as_array() {
                for t in list {
                    let mut path = Vec::new();
                    for p in t["track_mm"].as_array().ok_or_else(bad)? {
                        path.push([number(&p[0])? / 1000., -number(&p[1])? / 1000.]);
                    }
                    tracks.push(Track { level: level(t).ok_or_else(bad)?, path });
                }
            }
            Some(RailFrame { revision: f["revision"].as_u64().ok_or_else(bad)?, cars, animating: station["animating"].as_bool().ok_or_else(bad)? })
        };
        let mut changed = false;
        if let Some(w) = &mut self.world {
            let mut trains = Vec::new();
            for t in f["world"]["trains"].as_array().ok_or_else(bad)? {
                let Some(line) = w.index.lines.iter().position(|l| t["railway"] == l.railway) else { continue };
                if t["opacity"] == 0. {
                    continue;
                }
                let point = PointE7::try_from([integer(&t["lon_e7"])?, integer(&t["lat_e7"])?]).map_err(|_| bad())?;
                trains.push(TrainDot {
                    line,
                    point,
                    express: t["express"].as_bool().ok_or_else(bad)?,
                    highlight: t["highlight"].as_bool().ok_or_else(bad)?,
                    cars: t["cars"].as_u64().unwrap_or(1).min(32) as u8,
                    yaw: number(&t["yaw"])?,
                });
            }
            let mpp = self.scene.camera().snapshot(1.).metres_per_point() / self.scene.viewport().scale_factor;
            changed = w.set_train_dots(trains, mpp);
        }
        changed |= self.scene.set_rail_frame(frame);
        self.scene.set_occupied_tracks(tracks);
        self.dirty |= changed;
        Ok(changed)
    }

    pub fn follow_train(&mut self) -> Result<(), ApiError> {
        let w = self.world.as_mut().ok_or_else(|| invalid("no world index"))?;
        w.follow_train(self.scene.camera(), self.scene.reduced_motion());
        self.dirty = true;
        Ok(())
    }
}
