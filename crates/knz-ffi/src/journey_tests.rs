//! The demo of SPEC §12, headless: one `Journey`, two real `Session`s, the
//! scripted trains, and the host loop of SPEC §8.2 over the JSON wire. Also
//! the stride's way from one station to the other (§8.4).

use std::collections::{BTreeMap, VecDeque};
use std::sync::OnceLock;

use knz_core::package::Verify;
use knz_core::testkit::{rfc3339, sha256_tag};
use knz_core::{LoadedPackage, OpenOptions, Profile};
use knz_scene::testkit::synthetic_world;
use knz_transit::calibration::{validate, CalibrationDoc, OpenPackage};
use knz_transit::car::Side;
use knz_transit::ids::{RailDirection, RailwayId, ServiceDate, StationRef};
use knz_transit::journey::{Boarded, Command, Event, HelpReason, Journey, JourneyPlan, Phase, Place, ReplyError, StationData, Target};
use knz_transit::provider::demo;
use knz_transit::{DataMode, EngineClock, ScriptedProvider, ServiceKey, TransitDataProvider};
use serde_json::{json, Value};

use crate::api::{ApiError, Package, Session};

const A: &str = "synthetic-transit-a";
const B: &str = "synthetic-transit-b";
/// Both walks begin or end at the west entrance.
const ENTRANCE: u32 = 100;
const T: i64 = demo::T_UNIX_MS;

// What the traveller is shown in the three demos. `transit::tests` plays them through the JSON bridge.

/// StepFree, the lift at B fails on the way to the platform.
pub(crate) const STEP_FREE: &[&str] = &[
    "T-60 planning",
    "T-60 prompt choose_service services [L2 car 2, L3 car 2] too_tight [L1]: Choose a train",
    "T-60 walk_to_train L2",
    "T-60 guide 100 -> 434 via ev-b in 137298 ms",
    "T-20 notify car_changed L2 car 6 (avoids_outage): a lift at Demo B is out of service",
    "T-20 guide 101 -> 412 via ev-b in 164194 ms",
    "T+141 on_platform L2",
    "T+360 confirm_boarding L2",
    "T+360 prompt boarding L2 car 6: Your train is arriving. Are you on car 6?",
    "T+395 riding L2",
    "T+395 stride a 1080 (0 samples)",
    "T+395 map unmount a",
    "T+395 map follow_train k=0",
    "T+570 notify approaching L2: Demo B is next. Get ready to leave the train",
    "T+570 map mount b",
    "T+570 map fly_to b 412",
    "T+660 confirm_alighting L2",
    "T+660 prompt alighting L2: Arriving at Demo B. Are you off the train?",
    "T+665 walk_to_goal",
    "T+665 stride b 1080 (0 samples)",
    "T+665 pin b 412",
    "T+665 guide 412 -> 100 via ev-a in 211797 ms",
    "T+873 done",
];

/// Both lifts at B fail during the ride.
pub(crate) const LIFTS_OUT: &[&str] = &[
    "T-60 planning",
    "T-60 prompt choose_service services [L2 car 2, L3 car 2] too_tight [L1]: Choose a train",
    "T-60 walk_to_train L2",
    "T-60 guide 100 -> 434 via ev-b in 137298 ms",
    "T+73 on_platform L2",
    "T+360 confirm_boarding L2",
    "T+360 prompt boarding L2 car 2: Your train is arriving. Are you on car 2?",
    "T+395 riding L2",
    "T+395 stride a 1080 (0 samples)",
    "T+395 map unmount a",
    "T+395 map follow_train k=4",
    "T+450 needs_help no_step_free_exit",
    "T+450 notify help (no_step_free_exit): There is no step-free way out of Demo B now. Stay on the train and contact staff",
];

/// Fastest, with a pause that misses L1.
pub(crate) const FASTEST: &[&str] = &[
    "T-60 planning",
    "T-60 prompt choose_service services [L1 car 2, L2 car 2, L3 car 2] too_tight []: Choose a train",
    "T-60 walk_to_train L1",
    "T-60 guide 100 -> 434 via stairs-c in 118888 ms",
    "T+23 prompt next_service L2 car 2: You will not reach this train in time. Take the next one, car 2?",
    "T+60 walk_to_train L2",
    "T+156 on_platform L2",
    "T+360 confirm_boarding L2",
    "T+360 prompt boarding L2 car 2: Your train is arriving. Are you on car 2?",
];

fn world() -> &'static BTreeMap<String, Vec<u8>> {
    static FILES: OnceLock<BTreeMap<String, Vec<u8>>> = OnceLock::new();
    FILES.get_or_init(synthetic_world)
}

fn session(station: &str) -> Session {
    Session::new(&Package::from_vec(world()[&format!("{station}.knznav")].clone(), Verify::Full).unwrap())
}

fn try_call(s: &mut Session, method: &str, payload: &Value) -> Result<Value, ApiError> {
    s.call(method, payload.to_string().as_bytes()).map(|out| serde_json::from_str(&out).unwrap())
}

fn call(s: &mut Session, method: &str, payload: Value) -> Value {
    try_call(s, method, &payload).unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn station_data(station: &str) -> StationData {
    let bytes = &world()[&format!("{station}.knznav")];
    let package = LoadedPackage::from_slice(bytes, &OpenOptions::default()).unwrap();
    let doc = CalibrationDoc::parse(&world()[&format!("{station}.transit-calibration.v1.json")]).unwrap();
    let sha = sha256_tag(bytes);
    let calibration = validate(doc, OpenPackage { package: &package, sha256: sha.strip_prefix("sha256:").unwrap() }, DataMode::Demo).unwrap();
    StationData { face: calibration.faces.into_iter().next(), platform: None, no_indoor_map: false }
}

/// The trip a session guides, walked at a steady pace in the time the route was priced with.
struct Walker {
    distance_m: f64,
    duration_ms: f64,
    walked_ms: f64,
}

struct Demo {
    journey: Journey,
    /// A, until the map drops it, and B.
    sessions: [Option<Session>; 2],
    walkers: [Option<Walker>; 2],
    provider: ScriptedProvider,
    now: i64,
    paused: bool,
    /// Overlays are fetched every minute.
    polling: bool,
    out_of_service: [Vec<&'static str>; 2],
    step_free: bool,
    phase: Option<Value>,
    /// What the traveller is shown: phases, services, cars, reasons and prompts.
    script: Vec<String>,
}

impl Demo {
    fn start(profile: Profile) -> Self {
        let plan = JourneyPlan {
            profile,
            assistance_lead_ms: 0,
            railway: RailwayId::new(demo::RAILWAY).unwrap(),
            direction: RailDirection::new(demo::EASTBOUND).unwrap(),
            a: StationRef::new(demo::STATION_A).unwrap(),
            b: StationRef::new(demo::STATION_B).unwrap(),
            goal: Place::NodeId(ENTRANCE),
        };
        let mut demo = Self {
            journey: Journey::new(plan, Place::NodeId(ENTRANCE), station_data(A), station_data(B)),
            sessions: [Some(session(A)), Some(session(B))],
            walkers: [None, None],
            provider: ScriptedProvider::new(),
            now: demo::CLOCK_START_UNIX_MS,
            paused: false,
            polling: true,
            out_of_service: [Vec::new(), Vec::new()],
            step_free: profile == Profile::StepFree,
            phase: None,
            script: Vec::new(),
        };
        // Stands in for the stride A's radio fixes would have taught.
        call(demo.sessions[0].as_mut().unwrap(), "position.calibration", json!({ "stride_milli": 1080 }));
        // Both sessions are up to date before the journey hears of them.
        for event in [Side::A, Side::B].map(|side| demo.poll(side)) {
            demo.on(event);
        }
        demo.transit();
        demo
    }

    fn say(&mut self, what: String) {
        self.script.push(format!("T{:+} {what}", (self.now - T) / 1000));
    }

    /// The host loop of §8.2. It decides nothing about trains, cars or time.
    fn on(&mut self, event: Event) {
        let mut queue: VecDeque<Command> = self.journey.on(event, EngineClock::exact(self.now)).into();
        self.note_phase();
        while let Some(command) = queue.pop_front() {
            let reply = self.run(&command);
            queue.extend(self.journey.on(Event::Reply { id: command.id, revision: command.revision, reply }, EngineClock::exact(self.now)));
            self.note_phase();
        }
    }

    fn note_phase(&mut self) {
        let phase = serde_json::to_value(self.journey.phase()).unwrap();
        if self.phase.as_ref() != Some(&phase) {
            let service = self.journey.phase().service().map(|s| format!(" {}", s.train_number)).unwrap_or_default();
            let reason = phase["reason"].as_str().map(|r| format!(" {r}")).unwrap_or_default();
            self.say(format!("{}{service}{reason}", phase["kind"].as_str().unwrap()));
            self.phase = Some(phase);
        }
    }

    fn run(&mut self, command: &Command) -> Result<Value, ReplyError> {
        let (method, payload) = (command.method.as_str(), &command.payload);
        let side = match command.target {
            Target::SessionA => 0,
            Target::SessionB => 1,
            Target::Map => {
                if payload["drop_session"] == "a" {
                    self.sessions[0] = None;
                }
                let car = payload.get("k").map(|k| format!(" k={k}")).unwrap_or_default();
                let station = payload["station"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
                let node = payload["node_id"].as_u64().map(|n| format!(" {n}")).unwrap_or_default();
                self.say(format!("map {method}{station}{node}{car}"));
                return Ok(if method == "mount" { json!({ "generation": 1 }) } else { json!({}) });
            }
            Target::Host => {
                let of = |key: &str| payload[key]["train_number"].as_str().map(|s| format!(" {s}")).unwrap_or_default();
                let car = |key: &str| payload[key]["number"].as_u64().map(|n| format!(" car {n}")).unwrap_or_default();
                let list = |key: &str| {
                    let entry = |o: &Value| match o["car"]["number"].as_u64() {
                        Some(car) => format!("{} car {car}", o["service"]["train_number"].as_str().unwrap()),
                        None => o["service"]["train_number"].as_str().unwrap().to_owned(),
                    };
                    payload[key].as_array().map(|list| format!(" {key} [{}]", list.iter().map(entry).collect::<Vec<_>>().join(", "))).unwrap_or_default()
                };
                let what = format!("{}{}{}{}{}", payload["kind"].as_str().unwrap(), of("service"), car("car"), list("services"), list("too_tight"));
                let why = payload["reason"].as_str().map(|r| format!(" ({r})")).unwrap_or_default();
                self.say(format!("{method} {what}{why}: {}", payload["text"]["en"].as_str().unwrap()));
                return Ok(json!({}));
            }
        };
        let reply = try_call(self.sessions[side].as_mut().expect("no command after the session is dropped"), method, payload);
        let reply = reply.map_err(|e| ReplyError { code: e.code, message: e.message })?;
        if self.step_free {
            assert_no_steps(&reply);
        }
        if method == "position.calibration" {
            let station = ["a", "b"][side];
            self.say(format!("stride {station} {} ({} samples)", reply["stride_milli"], reply["samples"]));
        }
        if method == "position.pin" {
            self.say(format!("pin {} {}", ["a", "b"][side], payload["at"]["node_id"]));
        }
        if method == "route.plan" && payload["guidance"] == true {
            assert_eq!(reply["outcome"], "route");
            let (distance_m, duration_ms) = (reply["distance_m"].as_f64().unwrap(), reply["duration_s"].as_f64().unwrap() * 1000.0);
            self.walkers[side] = Some(Walker { distance_m, duration_ms, walked_ms: 0.0 });
            let transitions = reply["guidance"]["transitions"].as_array().unwrap();
            let via: Vec<_> = transitions.iter().flat_map(|t| t["asset_ids"].as_array().unwrap()).map(|id| id.as_str().unwrap()).collect();
            self.say(format!("guide {} -> {} via {} in {} ms", payload["from"]["node_id"], payload["to"]["node_id"], via.join(" "), duration_ms.round()));
        }
        Ok(reply)
    }

    fn outages(&mut self, side: Side, assets: &[&'static str]) {
        self.out_of_service[if side == Side::A { 0 } else { 1 }] = assets.to_vec();
        let event = self.poll(side);
        self.on(event);
    }

    /// Fetches the overlay of one station, and tells what its session makes of it.
    fn poll(&mut self, side: Side) -> Event {
        let (index, id) = if side == Side::A { (0, A) } else { (1, B) };
        let assets = &self.out_of_service[index];
        let list: Vec<Value> = assets.iter().map(|a| json!({ "asset_id": a, "status": "out_of_service" })).collect();
        let overlay = json!({ "station_id": id, "generated_at": rfc3339(self.now), "valid_until": rfc3339(self.now + 3_600_000), "outages": list });
        let session = self.sessions[index].as_mut().unwrap();
        let fence = serde_json::from_value(call(session, "overlay.apply", overlay)["fence"].clone()).unwrap();
        let status = call(session, "overlay.status", json!({ "now_unix_ms": self.now }));
        Event::Overlay {
            side,
            fence,
            lift_out: !assets.is_empty(),
            generated_at_unix_ms: status["generated_at_unix_ms"].as_i64(),
            valid_until_unix_ms: status["valid_until_unix_ms"].as_i64(),
        }
    }

    fn transit(&mut self) {
        self.provider.advance(self.now);
        let railway = RailwayId::new(demo::RAILWAY).unwrap();
        let network = self.provider.network(&railway, ServiceDate::new(2030, 1, 1).unwrap()).unwrap();
        self.on(Event::Transit { networks: vec![network], live: self.provider.live(&railway) });
    }

    /// Lets time pass, a second at a time, up to `until` seconds after T.
    fn run_to(&mut self, until: i64) {
        while self.now < T + until * 1000 {
            self.now += 1000;
            if self.polling && (self.now - T) % 60_000 == 0 {
                for (i, side) in [Side::A, Side::B].into_iter().enumerate() {
                    if self.sessions[i].is_some() {
                        let event = self.poll(side);
                        self.on(event);
                    }
                }
            }
            for (i, side) in [Side::A, Side::B].into_iter().enumerate() {
                let walks = if side == Side::A { self.journey.phase().service().is_some() } else { matches!(self.journey.phase(), Phase::WalkToGoal) };
                let (Some(walker), Some(session), true) = (&mut self.walkers[i], &mut self.sessions[i], walks) else { continue };
                if !self.paused {
                    walker.walked_ms = (walker.walked_ms + 1000.0).min(walker.duration_ms);
                }
                let progress_m = walker.distance_m * walker.walked_ms / walker.duration_ms;
                // After `nav.end` there is no guidance to walk along.
                let Ok(reply) = try_call(session, "position.scrub", &json!({ "progress_m": progress_m, "timestamp_ms": self.now })) else { continue };
                if let Some(event) = Event::walk(side, &reply) {
                    self.on(event);
                }
            }
            self.transit();
        }
    }

    fn choose(&mut self, number: &str) {
        let offers = self.journey.offers(EngineClock::exact(self.now)).unwrap();
        let key: ServiceKey = offers.offers.iter().map(|o| &o.key).find(|k| k.train_number.as_str() == number).unwrap().clone();
        self.on(Event::Choose(key));
    }
}

fn assert_no_steps(reply: &Value) {
    for transition in reply["guidance"]["transitions"].as_array().into_iter().flatten() {
        assert_eq!(transition["kind"], "elevator", "a StepFree guidance has {transition}");
    }
}

#[track_caller]
fn assert_script(demo: &Demo, golden: &[&str]) {
    assert_eq!(demo.script, golden, "\n{:#?}", demo.script);
}

#[test]
fn demo_script_golden_step_free() {
    let mut demo = Demo::start(Profile::StepFree);
    demo.choose("L2");
    demo.run_to(-20);
    demo.outages(Side::B, &["ev-b"]);
    demo.run_to(395);
    demo.on(Event::ImOn(Boarded::AsAdvised));
    demo.run_to(665);
    demo.on(Event::ImOff);
    demo.run_to(900);
    assert_eq!(demo.journey.phase(), &Phase::Done);
    assert_script(&demo, STEP_FREE);
}

#[test]
fn demo_script_golden_both_lifts_out_while_riding() {
    let mut demo = Demo::start(Profile::StepFree);
    demo.choose("L2");
    demo.run_to(395);
    demo.on(Event::ImOn(Boarded::AsAdvised));
    demo.run_to(450);
    demo.outages(Side::B, &["ev-b", "ev-a"]);
    demo.run_to(700);
    assert_eq!(demo.journey.phase(), &Phase::NeedsHelp { reason: HelpReason::NoStepFreeExit });
    assert_script(&demo, LIFTS_OUT);
}

#[test]
fn demo_script_golden_fastest_pause_suggests_l2() {
    let mut demo = Demo::start(Profile::Fastest);
    demo.choose("L1");
    demo.run_to(-40);
    demo.paused = true;
    demo.run_to(60);
    demo.choose("L2");
    demo.paused = false;
    demo.run_to(395);
    assert_script(&demo, FASTEST);
}

/// 1.08 is read at A before the reset and seeded at B, and nothing else comes along.
#[test]
fn stride_survives_reset() {
    let stride = |milli: i64, samples: u8| json!({ "stride_milli": milli, "samples": samples });
    let altitude = |reply: &Value| reply["estimate"]["baro"]["altitude_m"].clone();
    let baro = |at: i64, hpa: f64| json!({ "baro": (0..20).map(|k| json!({ "timestamp_ms": at + k * 100, "pressure_hpa": hpa })).collect::<Vec<_>>() });

    let mut a = session(A);
    call(&mut a, "position.calibration", json!({ "stride_milli": 1080 }));
    call(&mut a, "position.pin", json!({ "at": { "node_id": ENTRANCE }, "timestamp_ms": 1_000 }));
    assert!(altitude(&call(&mut a, "position.sensors", baro(1_100, 1_005.0))).is_number(), "the pin and the samples set a reference");
    let read = call(&mut a, "position.calibration", json!({}));
    assert_eq!(read, stride(1080, 0));
    assert_eq!(a.call("position.calibration", b"").unwrap(), read.to_string(), "no payload reads too");
    assert_eq!(call(&mut a, "position.reset", json!({})), json!({}));
    assert_eq!(call(&mut a, "position.calibration", json!({})), stride(1000, 0), "the reset forgets it");

    let mut b = session(B);
    assert_eq!(call(&mut b, "position.calibration", json!({ "stride_milli": read["stride_milli"] })), stride(1080, 0));
    assert_eq!(call(&mut b, "position.estimate", json!({}))["estimate"], Value::Null);
    // The barometer reference of both is empty: a place alone gives no height.
    for s in [&mut a, &mut b] {
        let pinned = call(s, "position.pin", json!({ "at": { "node_id": ENTRANCE }, "timestamp_ms": 60_000 }));
        assert!(pinned["estimate"].is_object());
        assert_eq!(pinned["estimate"]["baro"], Value::Null);
    }
    assert_eq!(call(&mut b, "position.calibration", json!({})), stride(1080, 0), "the pin keeps the seed");

    for (seed, kept) in [(9_900, 1_500), (100, 600), (-5, 600), (1_500, 1_500), (600, 600)] {
        assert_eq!(call(&mut b, "position.calibration", json!({ "stride_milli": seed })), stride(kept, 0), "{seed}");
    }
}

#[test]
fn malformed_calibration_changes_nothing() {
    let mut s = session(A);
    call(&mut s, "position.calibration", json!({ "stride_milli": 1080 }));
    for payload in [
        json!({ "stride_milli": null }),
        json!({ "stride_milli": "1080" }),
        json!({ "stride_milli": 1080.5 }),
        json!({ "stride_milli": 900, "samples": 7 }),
        json!({ "scale": 1.08 }),
        json!([1080]),
    ] {
        assert_eq!(try_call(&mut s, "position.calibration", &payload).unwrap_err().code, "invalid_request", "{payload}");
    }
    assert!(s.call("position.calibration", b"{").is_err());
    assert_eq!(call(&mut s, "position.calibration", json!({}))["stride_milli"], 1080);
}

/// Without a new overlay the lifts are no longer vouched for after 10 minutes, and guidance goes on.
#[test]
fn old_lift_data_is_reported_by_real_sessions() {
    let mut demo = Demo::start(Profile::StepFree);
    demo.polling = false;
    demo.choose("L2");
    demo.run_to(395);
    demo.on(Event::ImOn(Boarded::AsAdvised));
    let said = |demo: &Demo| demo.script.iter().filter(|line| line.contains("lift_status")).cloned().collect::<Vec<_>>();
    demo.run_to(540);
    assert!(said(&demo).is_empty(), "{:?}", said(&demo));
    demo.run_to(600);
    assert_eq!(said(&demo), ["T+541 notify lift_status: Demo B: lift status not confirmed"]);
}

/// Assisted in a session may use stairs. In a journey it gets the lifts, or staff.
#[test]
fn assisted_journeys_stay_step_free_in_real_sessions() {
    let mut demo = Demo::start(Profile::Assisted);
    demo.step_free = true;
    demo.choose("L2");
    assert!(demo.script.last().unwrap().contains("via ev-b in 137298 ms"), "{:?}", demo.script);
    demo.run_to(0);
    // Past the lift: the door is still within reach.
    demo.outages(Side::A, &["ev-a", "ev-b"]);
    assert_eq!(demo.script.len(), 4, "{:?}", demo.script);

    let mut demo = Demo::start(Profile::Assisted);
    demo.step_free = true;
    demo.choose("L2");
    demo.run_to(-40);
    demo.outages(Side::A, &["ev-a", "ev-b"]);
    assert_eq!(demo.journey.phase(), &Phase::NeedsHelp { reason: HelpReason::NoStepFreeEntry }, "{:?}", demo.script);
}

/// "I'm on" comes after the train has reached B: A's stride still gets there.
#[test]
fn a_late_im_on_keeps_the_stride_between_real_sessions() {
    let mut demo = Demo::start(Profile::StepFree);
    demo.choose("L2");
    demo.run_to(700);
    demo.on(Event::ImOn(Boarded::AsAdvised));
    demo.on(Event::ImOff);
    let strides: Vec<_> = demo.script.iter().filter(|line| line.contains(" stride ")).collect();
    assert_eq!(strides, ["T+700 stride a 1080 (0 samples)", "T+700 stride b 1080 (0 samples)"]);
}
