//! `transit.frame`: where to draw the trains now (SPEC §9.5, §9.6).
//!
//! ```text
//! { "revision": 7,
//!   "world": { "animating": true, "trains": [
//!     { "railway", "train_number", "direction", "express", "status",
//!       "observed_at_unix_ms", "lon_e7", "lat_e7", "opacity", "highlight" } ] },
//!   "station": { "animating": false, "cars": [
//!     { "express", "pos": [x, y, z], "yaw", "length_scale", "level_id", "highlight" } ] } }
//! ```
//!
//! * `revision` moves when, and only when, the rest of the frame changed.
//! * `animating` asks for another frame at once. The two are apart, so that a
//!   train far away does not keep the view of a station awake. While neither
//!   is set, ask about once a second: a standing train has to leave some time.
//! * `status` is the age of the data behind a train. `timetable_fallback`
//!   means the timetable alone moves it: label it "scheduled".
//! * `station` is the station named in the call, or `null` when none was named
//!   or it has no calibration. `pos`, `yaw` and `length_scale` are those of a
//!   prop instance of `knz-scene`: metres, east, up and south; the yaw turns
//!   from east to north; the mesh is 20 m long.
//!
//! Nothing here feeds the car choice or the catch math.

use std::io::Write;
use std::sync::Arc;

use knz_transit::calibration::{Calibration, Face, Formation};
use knz_transit::ids::{RailDirection, RailwayId, TrainNumber};
use knz_transit::live::{match_train, LiveTrain, TrainMatch};
use knz_transit::motion::{block_mm, estimate, nose_offset_mm, place_cars, FaceCar, MotionInput, TrainMotion};
use knz_transit::network::{NetworkStation, Service};
use knz_transit::{LiveDoc, LiveStatus, Network, ServiceKey};
use serde::Serialize;

use super::{Marks, Provider};
use crate::api::ApiError;

/// Which trains run is looked up anew once per this long, at its start, so
/// that it depends on the time and the documents and not on earlier calls.
const ROSTER_MS: i64 = 5_000;
/// A train moves when its estimate does within this long.
const LOOK_AHEAD_MS: i64 = 100;
/// A clock that goes back further than this starts the picture over.
const REWIND_MS: i64 = 5_000;
/// Level below which a train's mesh stands on the track bed, as static trains do.
const TRACK_DROP_MM: f64 = 1_000.0;
/// A station counts as passed when it is this close to the straight line
/// between two stops, as a share of that line's length.
const PASS_OFF_LINE: f64 = 0.25;

/// What a frame is drawn from.
pub(super) struct Scene<'a> {
    pub networks: &'a [Arc<Network>],
    /// Changes with `networks`.
    pub epoch: u64,
    pub provider: &'a Provider,
    pub station: Option<&'a Calibration>,
    pub marks: Option<&'a Marks>,
}

/// One train that may be drawn.
struct Row {
    /// Its service: positions in `networks` and in that network's services. `None` without a single match.
    service: Option<(usize, usize)>,
    /// A network of its railway, for the stations' places.
    network: usize,
    key: ServiceKey,
    /// Its place in the live documents and there.
    live: Option<(usize, usize)>,
    motion: TrainMotion,
}

#[derive(Default)]
pub(super) struct Frames {
    rows: Vec<Row>,
    live: Vec<Arc<LiveDoc>>,
    /// The time and the epoch `rows` were made for.
    made_for: Option<(i64, u64)>,
    drawn_at: Option<i64>,
    revision: u64,
    body: Vec<u8>,
    scratch: Vec<u8>,
    cars: Vec<FaceCar>,
}

#[derive(Serialize)]
struct Body<'a> {
    world: World<'a>,
    station: Option<Station<'a>>,
}

#[derive(Serialize)]
struct World<'a> {
    animating: bool,
    trains: Vec<Dot<'a>>,
}

#[derive(Serialize)]
struct Dot<'a> {
    railway: &'a RailwayId,
    train_number: &'a TrainNumber,
    direction: &'a RailDirection,
    express: bool,
    cars: Option<u8>,
    yaw: f64,
    status: LiveStatus,
    observed_at_unix_ms: Option<i64>,
    lon_e7: i32,
    lat_e7: i32,
    opacity: f64,
    highlight: bool,
}

#[derive(Serialize)]
struct Station<'a> {
    animating: bool,
    cars: Vec<Car<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tracks: Vec<Track<'a>>,
}

#[derive(Serialize)]
struct Track<'a> {
    level_id: &'a str,
    track_mm: &'a [[i32; 3]],
}

#[derive(Serialize)]
struct Car<'a> {
    express: bool,
    pos: [f64; 3],
    yaw: f64,
    length_scale: f64,
    level_id: &'a str,
    highlight: bool,
}

/// Rounded to `1 / scale`: a shorter text, and no new revision for a change nobody can see.
fn round(value: f64, scale: f64) -> f64 {
    let rounded = (value * scale).round() / scale;
    // No "-0.0".
    rounded + 0.0
}

/// A train type that stops everywhere. Every other one is drawn as an express.
fn express(service: &Service) -> bool {
    !matches!(service.train_type.ja.as_str(), "各停" | "各駅停車" | "普通")
}

fn yaw(from: &NetworkStation, to: &NetworkStation) -> f64 {
    let north = f64::from(to.lat_e7) - f64::from(from.lat_e7);
    let east = (f64::from(to.lon_e7) - f64::from(from.lon_e7)) * (f64::from(from.lat_e7) * 1e-7).to_radians().cos();
    round(north.atan2(east), 1e5)
}

fn between(from: &NetworkStation, to: &NetworkStation, share: f64) -> (i32, i32) {
    let mix = |a: i32, b: i32| (f64::from(a) + (f64::from(b) - f64::from(a)) * share).round() as i32;
    (mix(from.lon_e7, to.lon_e7), mix(from.lat_e7, to.lat_e7))
}

impl Frames {
    pub(super) fn draw(&mut self, scene: &Scene<'_>, now: i64, reduced_motion: bool) -> Result<String, ApiError> {
        let dt_ms = self.drawn_at.map_or(0, |at| now - at);
        if dt_ms < -REWIND_MS {
            self.rows.clear();
            self.made_for = None;
        }
        self.drawn_at = Some(now);
        self.refresh(scene, now);

        let mut world = World { animating: false, trains: Vec::with_capacity(self.rows.len()) };
        let mut station = scene.station.map(|_| Station { animating: false, cars: Vec::new(), tracks: Vec::new() });
        for row in &mut self.rows {
            let Some(network) = scene.networks.get(row.network) else { continue };
            let stations = &network.doc().stations;
            let live = row.live.and_then(|(doc, train)| Some((&self.live[doc], self.live[doc].trains.get(train)?)));
            let status = live.map_or(LiveStatus::TimetableFallback, |(doc, train)| LiveStatus::of(train, doc.upstream, row.service.is_some(), now));
            let sighted = live.map(|(_, train)| train).filter(|_| status != LiveStatus::TimetableFallback);
            let highlight = row.service.is_some() && scene.marks.is_some_and(|marks| marks.service == row.key);
            let observed_at_unix_ms = sighted.map(|train| train.observed_at_unix_ms);

            let Some((at, service)) = row.service.and_then(|(at, s)| Some((scene.networks.get(at)?, scene.networks.get(at)?.services().get(s)?))) else {
                // No single service: drawn where it was seen, standing.
                let Some(train) = sighted else { continue };
                let Some(from) = stations.get(usize::from(train.from)) else { continue };
                let to = train.to.and_then(|to| stations.get(usize::from(to)));
                let (lon_e7, lat_e7) = to.map_or((from.lon_e7, from.lat_e7), |to| between(from, to, 0.5));
                world.trains.push(Dot {
                    railway: &row.key.railway,
                    train_number: &row.key.train_number,
                    direction: &train.direction,
                    express: false,
                    cars: train.cars,
                    yaw: to.map_or(0., |to| yaw(from, to)),
                    status,
                    observed_at_unix_ms,
                    lon_e7,
                    lat_e7,
                    opacity: 1.0,
                    highlight,
                });
                continue;
            };
            if sighted.is_none() && !runs(at, service, now, now) {
                continue;
            }

            let sighting = sighted.and_then(|train| train.locate(service));
            let delay_ms = sighted.and_then(|train| train.delay_s).map_or(0, |s| i64::from(s) * 1000);
            let freeze = status == LiveStatus::LiveAging;
            let target = estimate(at, service, delay_ms, now, sighting);
            let shown = row.motion.step(MotionInput { target, dt_ms, freeze, reduced_motion });
            let ahead = estimate(at, service, delay_ms, now + LOOK_AHEAD_MS, sighting);
            let moving = !reduced_motion && (shown.animating || (!freeze && ahead > target && ahead > shown.position));

            let last = service.stops.len() - 1;
            let block = (shown.position.max(0.0) as usize).min(last.saturating_sub(1));
            let (from, to) = (&stations[usize::from(service.stops[block].station)], &stations[usize::from(service.stops[block + 1].station)]);
            let (lon_e7, lat_e7) = between(from, to, (shown.position - block as f64).clamp(0.0, 1.0));
            world.animating |= moving;
            world.trains.push(Dot {
                railway: &row.key.railway,
                train_number: &row.key.train_number,
                direction: &service.direction,
                express: express(service),
                cars: sighted.and_then(|t| t.cars).or(service.cars),
                yaw: yaw(from, to),
                status,
                observed_at_unix_ms,
                lon_e7,
                lat_e7,
                opacity: round(f64::from(shown.opacity), 100.0),
                highlight,
            });

            let (Some(calibration), Some(station)) = (scene.station, &mut station) else { continue };
            for valid in &calibration.faces {
                let face = valid.face();
                if &face.railway != at.railway() || !valid.serves(&service.direction) {
                    continue;
                }
                let Some(offset) = at.station_index(&face.station).and_then(|s| offset_mm(at, service, shown.position, s)) else { continue };
                let marked = scene.marks.filter(|_| highlight).and_then(|marks| marks.car_at(&face.station));
                let known = sighted.and_then(|train| train.cars).or(service.cars);
                let Some(formation) = formation(face, marked.map(|(id, _)| id.as_str()), known) else { continue };
                place_cars(face, formation, offset, &mut self.cars);
                if self.cars.is_empty() {
                    continue;
                }
                station.tracks.push(Track { level_id: &face.level_id, track_mm: &face.track_mm });
                station.animating |= moving;
                let length_scale = round((f64::from(formation.car_pitch_mm) / 1000.0 - 0.6) / 20.0, 1e4);
                station.cars.extend(self.cars.iter().map(|car| Car {
                    express: express(service),
                    pos: [car.center_mm[0], car.center_mm[2] - TRACK_DROP_MM, -car.center_mm[1]].map(|mm| round(mm / 1000.0, 1e3)),
                    yaw: round(car.heading[1].atan2(car.heading[0]), 1e5),
                    length_scale,
                    level_id: &face.level_id,
                    highlight: marked.is_some_and(|(id, k)| *id == formation.formation_id && *k == car.k),
                }));
            }
        }

        let failed = |e: serde_json::Error| ApiError::new("internal", e.to_string());
        self.scratch.clear();
        serde_json::to_writer(&mut self.scratch, &Body { world, station }).map_err(failed)?;
        if self.scratch != self.body {
            std::mem::swap(&mut self.scratch, &mut self.body);
            self.revision += 1;
        }
        let mut out = Vec::with_capacity(self.body.len() + 32);
        // Writing to a `Vec` cannot fail.
        let _ = write!(out, "{{\"revision\":{},", self.revision);
        out.extend_from_slice(&self.body[1..]);
        String::from_utf8(out).map_err(|e| ApiError::new("internal", e.to_string()))
    }

    /// Looks up which trains run, when the documents changed or [`ROSTER_MS`] passed.
    fn refresh(&mut self, scene: &Scene<'_>, now: i64) {
        let made_for = Some((now.div_euclid(ROSTER_MS) * ROSTER_MS, scene.epoch));
        let mut live: Vec<Arc<LiveDoc>> = Vec::new();
        for (i, network) in scene.networks.iter().enumerate() {
            if scene.networks[..i].iter().all(|n| n.railway() != network.railway()) {
                live.extend(scene.provider.live(network.railway()));
            }
        }
        let same_live = live.len() == self.live.len() && live.iter().zip(&self.live).all(|(a, b)| Arc::ptr_eq(a, b));
        if same_live && self.made_for == made_for {
            return;
        }
        let Some((since, _)) = made_for else { return };
        let mut old = std::mem::take(&mut self.rows);
        let mut add = |service: Option<(usize, usize)>, network: usize, key: ServiceKey, live: Option<(usize, usize)>| {
            let motion = old.iter().position(|row| row.service.is_some() && service.is_some() && row.key == key).map(|at| old.swap_remove(at).motion);
            self.rows.push(Row { service, network, key, live, motion: motion.unwrap_or_default() });
        };

        for (d, doc) in live.iter().enumerate() {
            let Some(network) = scene.networks.iter().position(|n| n.railway() == &doc.railway) else { continue };
            for (t, train) in doc.trains.iter().enumerate() {
                let service = match match_train(scene.networks, &doc.railway, train, since) {
                    TrainMatch::One(found) => place_of(scene.networks, found.network, found.service),
                    _ => None,
                };
                let key = match service {
                    Some((n, s)) => scene.networks[n].key(&scene.networks[n].services()[s]),
                    None => unmatched_key(&scene.networks[network], train),
                };
                add(service, service.map_or(network, |(n, _)| n), key, Some((d, t)));
            }
        }
        for (n, network) in scene.networks.iter().enumerate().filter(|(_, network)| network.is_current(since)) {
            let doc = live.iter().find(|doc| &doc.railway == network.railway());
            if doc.is_some_and(|doc| doc.suspended()) {
                continue;
            }
            for (s, service) in network.services().iter().enumerate() {
                let reported = |doc: &&Arc<LiveDoc>| doc.ends(&service.train_number) || doc.trains.iter().any(|t| t.train_number == service.train_number);
                if runs(network, service, since, since + ROSTER_MS) && doc.filter(reported).is_none() {
                    add(Some((n, s)), n, network.key(service), None);
                }
            }
        }
        self.live = live;
        self.made_for = made_for;
    }
}

fn unmatched_key(network: &Network, train: &LiveTrain) -> ServiceKey {
    ServiceKey { railway: network.railway().clone(), service_date: network.service_date(), train_number: train.train_number.clone() }
}

fn place_of(networks: &[Arc<Network>], network: &Network, service: &Service) -> Option<(usize, usize)> {
    let n = networks.iter().position(|held| std::ptr::eq(held.as_ref(), network))?;
    Some((n, networks[n].services().iter().position(|held| std::ptr::eq(held, service))?))
}

/// The timetable has the service on its way at some time from `since` to `until`.
fn runs(network: &Network, service: &Service, since: i64, until: i64) -> bool {
    let first = service.stops.first().and_then(|s| s.departure_s);
    let last = service.stops.last().and_then(|s| s.arrival_s);
    matches!((first, last), (Some(first), Some(last)) if network.unix_ms(first) <= until && since <= network.unix_ms(last))
}

/// How far the nose is past its stop position at `station`. A train that
/// passes is taken to run straight between its two stops.
fn offset_mm(network: &Network, service: &Service, position: f64, station: u16) -> Option<f64> {
    if let Some(stop) = service.stop_pos(station) {
        return nose_offset_mm(position, stop, |i| block_mm(network, service, i));
    }
    let i = position.max(0.0) as usize;
    let (from, to) = (service.stops.get(i)?.station, service.stops.get(i + 1)?.station);
    let (whole, before, after) = (network.straight_mm(from, to)?, network.straight_mm(from, station)?, network.straight_mm(station, to)?);
    if whole <= 0.0 {
        return None;
    }
    // Where the foot of the station lies on the line, from the three sides of the triangle.
    let along = (whole * whole + before * before - after * after) / (2.0 * whole);
    let off_line = (before * before - along * along).max(0.0).sqrt();
    ((0.0..=whole).contains(&along) && off_line <= PASS_OFF_LINE * whole).then_some((position - i as f64) * whole - along)
}

/// The formation to draw: the one the guidance names, else one as long as
/// the train is known to be, else the first with a stop position.
fn formation<'f>(face: &'f Face, marked: Option<&str>, cars: Option<u8>) -> Option<&'f Formation> {
    let marked = face.formations.iter().find(|f| Some(f.formation_id.as_str()) == marked);
    marked.or_else(|| face.formations.iter().find(|f| f.nose_s_mm.is_some() && cars.is_none_or(|cars| f.cars == cars)))
}
