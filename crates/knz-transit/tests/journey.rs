//! The journey's contract (SPEC §8): every row of the state table, the host
//! loop's reply rules, restore, and a random walk through all events.
//!
//! The host here is the loop of §8.2 over two real `NavSession`s. Only
//! `nav.*` and `position.*` calls are acknowledged without doing anything.
mod common;

use common::*;
use knz_core::routing::graph::ConnectorKind;
use knz_core::routing::CostQuery;
use knz_core::testkit::rfc3339;
use knz_core::{Fence, NavSession, Profile, RouteOutcome, RouteRequest};
use knz_transit::car::{CarLabel, Side};
use knz_transit::doc::Name;
use knz_transit::ids::{RailDirection, RailwayId, ServiceDate, StationRef, UnixMs};
use knz_transit::journey::*;
use knz_transit::live::{LiveDoc, Notice, NoticeKind};
use knz_transit::provider::{demo, demo_network_doc};
use knz_transit::{DataMode, EngineClock, Network, ScriptedProvider, ServiceKey, TransitDataProvider};
use serde_json::{json, Value};
use std::sync::Arc;

const T: UnixMs = demo::T_UNIX_MS;
const S: i64 = 1000;
const START: UnixMs = demo::CLOCK_START_UNIX_MS;
const ENTRANCE: u32 = 100;
/// Access nodes of the cars by printed number (car 6 leads).
const CAR_2: u32 = NODES_BY_K[4];
const CAR_6: u32 = NODES_BY_K[0];

fn service(number: &str) -> ServiceKey {
    let network = ScriptedProvider::new();
    let network = network.network(&RailwayId::new(demo::RAILWAY).unwrap(), ServiceDate::new(2030, 1, 1).unwrap()).unwrap();
    let train_number = network.services().iter().find(|s| s.train_number.as_str() == number).unwrap().train_number.clone();
    ServiceKey { railway: network.railway().clone(), service_date: network.service_date(), train_number }
}

fn plan(profile: Profile) -> JourneyPlan {
    JourneyPlan {
        profile,
        assistance_lead_ms: 0,
        railway: RailwayId::new(demo::RAILWAY).unwrap(),
        direction: RailDirection::new(demo::EASTBOUND).unwrap(),
        a: StationRef::new(demo::STATION_A).unwrap(),
        b: StationRef::new(demo::STATION_B).unwrap(),
        goal: Place::NodeId(ENTRANCE),
    }
}

fn data(id: &str) -> StationData {
    StationData { face: Some(face(id, |_| {})), platform: None, no_indoor_map: false }
}

struct Host {
    journey: Journey,
    a: NavSession,
    b: NavSession,
    provider: ScriptedProvider,
    now: UnixMs,
    /// Every command run so far.
    log: Vec<Command>,
    /// Calls that answer with an error, each as often as it is listed.
    failing: Vec<&'static str>,
    /// No route may use stairs or an escalator.
    step_free: bool,
    overlays: i64,
    /// Doors at B without a way out, on top of the overlay's outages.
    closed_at_b: Vec<u32>,
    /// Arrives between the first `route.plan` without guidance and its reply.
    interrupt: Option<Event>,
}

impl Host {
    fn open(journey: Journey, now: UnixMs) -> Self {
        let step_free = matches!(journey.plan().profile, Profile::StepFree | Profile::Assisted);
        let (a, b) = (NavSession::new(package(A)), NavSession::new(package(B)));
        let mut host = Self {
            journey,
            a,
            b,
            provider: ScriptedProvider::new(),
            now,
            log: Vec::new(),
            failing: Vec::new(),
            step_free,
            overlays: 0,
            closed_at_b: Vec::new(),
            interrupt: None,
        };
        // Both sessions are open and up to date before the journey hears of them.
        for event in [Side::A, Side::B].map(|side| host.apply_overlay(side, &[])) {
            host.on(event);
        }
        host.tick(now);
        host
    }

    fn new(profile: Profile) -> Self {
        Self::open(Journey::new(plan(profile), Place::NodeId(ENTRANCE), data(A), data(B)), START)
    }

    /// The §8.2 loop: run, reply, run what follows. Returns all commands of this event.
    fn on(&mut self, event: Event) -> Vec<Command> {
        let first = self.log.len();
        let mut queue: std::collections::VecDeque<_> = self.journey.on(event, EngineClock::exact(self.now)).into();
        while let Some(command) = queue.pop_front() {
            let reply = self.run(&command);
            self.log.push(command.clone());
            if let Some(event) = self.interrupt.take_if(|_| command.payload["guidance"] == false) {
                queue.extend(self.journey.on(event, EngineClock::exact(self.now)));
            }
            queue.extend(self.journey.on(Event::Reply { id: command.id, revision: command.revision, reply }, EngineClock::exact(self.now)));
            assert!(self.log.len() < first + 200, "the loop ends");
        }
        self.log[first..].to_vec()
    }

    fn run(&mut self, command: &Command) -> Result<Value, ReplyError> {
        if let Some(at) = self.failing.iter().position(|m| *m == command.method) {
            self.failing.remove(at);
            return Err(ReplyError { code: "internal".into(), message: "test".into() });
        }
        let closed = |location: &Value| command.target == Target::SessionB && self.closed_at_b.iter().any(|n| location["node_id"] == *n);
        let session = match command.target {
            Target::SessionA => &mut self.a,
            Target::SessionB => &mut self.b,
            Target::Map if command.method == "mount" => return Ok(json!({ "generation": 1 })),
            Target::Map | Target::Host => return Ok(json!({})),
        };
        let p = &command.payload;
        let pkg = session.package().clone();
        let node = |location: &Value| pkg.graph().node_index(location["node_id"].as_u64().unwrap() as u32).unwrap();
        let profile = || serde_json::from_value::<Profile>(p["profile"].clone()).unwrap();
        Ok(match command.method.as_str() {
            "route.costs" => {
                let ends = |list: &Value| list.as_array().unwrap().iter().map(node).collect::<Vec<_>>();
                let (boarding, list) = if p["to_each"].is_object() { (true, &p["to_each"]["targets"]) } else { (false, &p["from_each"]["origins"]) };
                let nodes = ends(list);
                let query = if boarding {
                    CostQuery::ToEach { from: node(&p["to_each"]["from"]), targets: &nodes }
                } else {
                    CostQuery::FromEach { origins: &nodes, to: node(&p["from_each"]["to"]) }
                };
                let table = session.walk_costs(query, &RouteRequest::new(0, 0, profile()), p["now_unix_ms"].as_i64().unwrap()).unwrap();
                let rows = table.rows.iter().zip(list.as_array().unwrap());
                let rows: Vec<_> = rows
                    .map(|(row, l)| json!({ "node_id": l["node_id"], "cost": row.cost.filter(|_| !closed(l)).map(|c| json!({ "duration_s": c.duration_s, "distance_m": c.distance_m })) }))
                    .collect();
                json!({ "fence": table.fence, "stale_overlay": table.stale_overlay, "rows": rows })
            }
            "route.plan" if closed(&p["from"]) => json!({ "outcome": "no_route", "fence": session.fence(), "stale_overlay_warning": false }),
            "route.plan" => {
                assert!(!self.step_free || p["profile"] == "step_free", "sessions may use steps under any other profile");
                let outcome = session.route(&RouteRequest::new(node(&p["from"]), node(&p["to"]), profile()), p["now_unix_ms"].as_i64().unwrap()).unwrap();
                let (fence, stale) = (outcome.fence(), outcome.stale_overlay_warning());
                let refusal = |outcome: &str| json!({ "outcome": outcome, "fence": fence, "stale_overlay_warning": stale });
                match outcome {
                    RouteOutcome::Route(route) => {
                        let edges = pkg.graph().edges();
                        let steps = route.hops.iter().filter_map(|h| edges[h.edge as usize].connector).any(ConnectorKind::has_steps);
                        assert!(!self.step_free || (route.step_free && !steps), "a StepFree plan uses stairs or an escalator");
                        let guidance = if p["guidance"] == true { json!({ "transitions": [] }) } else { Value::Null };
                        json!({
                            "outcome": "route", "fence": fence, "stale_overlay_warning": stale,
                            "duration_s": route.duration_s, "distance_m": route.distance_m, "guidance": guidance,
                        })
                    }
                    RouteOutcome::StepFreeBlockedByOutage(_) => refusal("step_free_blocked_by_outage"),
                    RouteOutcome::NoRoute(_) => refusal("no_route"),
                }
            }
            "position.calibration" => {
                json!({ "stride_milli": p["stride_milli"].as_i64().unwrap_or(1080), "samples": if p["stride_milli"].is_i64() { 0 } else { 7 } })
            }
            "nav.start" => json!({ "nav": { "phase": { "kind": "guiding" } } }),
            "position.pin" => json!({ "estimate": { "node_id": p["at"]["node_id"] } }),
            "nav.end" | "position.reset" => json!({}),
            other => panic!("unknown session method {other}"),
        })
    }

    /// An overlay that stays fresh for the whole test, as if it was polled all along.
    fn overlay(&mut self, side: Side, outages: &[&str]) -> Vec<Command> {
        let event = self.apply_overlay(side, outages);
        self.on(event)
    }

    fn apply_overlay(&mut self, side: Side, outages: &[&str]) -> Event {
        let (session, id) = if side == Side::A { (&mut self.a, A) } else { (&mut self.b, B) };
        // A session takes an overlay only if it is newer than the last, by the second.
        self.overlays += 1;
        let generated = START + 3_600 * S + self.overlays * S;
        let list: Vec<Value> = outages.iter().map(|asset| json!({"asset_id": asset, "status": "out_of_service"})).collect();
        let overlay = json!({"station_id": id, "generated_at": rfc3339(generated), "valid_until": rfc3339(generated + 3_600_000), "outages": list});
        assert!(session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap().applied);
        let (fence, status) = (session.fence(), session.overlay_status(self.now));
        Event::Overlay {
            side,
            fence,
            lift_out: !outages.is_empty(),
            generated_at_unix_ms: status.generated_at_unix_ms,
            valid_until_unix_ms: status.valid_until_unix_ms,
        }
    }

    /// Moves the clock to `now`, with the provider's data of that moment.
    fn tick(&mut self, now: UnixMs) -> Vec<Command> {
        self.now = now;
        self.provider.advance(now);
        let live = self.provider.live(&self.journey.plan().railway.clone());
        self.transit(live)
    }

    fn transit(&mut self, live: Option<Arc<LiveDoc>>) -> Vec<Command> {
        let network = self.provider.network(&self.journey.plan().railway.clone(), ServiceDate::new(2030, 1, 1).unwrap()).unwrap();
        self.on(Event::Transit { networks: vec![network], live })
    }

    fn walk(&mut self, side: Side, state: WalkState, node_id: u32, remaining_ms: i64) -> Vec<Command> {
        self.on(Event::Walk { side, node_id: Some(node_id), remaining_ms, state })
    }

    fn walking(profile: Profile, number: &str) -> Self {
        let mut host = Self::new(profile);
        host.on(Event::Choose(service(number)));
        assert_eq!(host.phase(), &Phase::WalkToTrain { offer: service(number) });
        host
    }

    fn on_platform() -> Self {
        let mut host = Self::walking(Profile::StepFree, "L2");
        host.tick(T + 100 * S);
        host.walk(Side::A, WalkState::Arrived, CAR_2, 0);
        assert_eq!(host.phase(), &Phase::OnPlatform { offer: service("L2") });
        host
    }

    fn boarding() -> Self {
        let mut host = Self::on_platform();
        host.tick(T + 360 * S);
        assert_eq!(host.phase(), &Phase::ConfirmBoarding { offer: service("L2") });
        host
    }

    fn riding(boarded: Boarded) -> Self {
        let mut host = Self::boarding();
        host.tick(T + 400 * S);
        host.on(Event::ImOn(boarded));
        assert!(matches!(host.phase(), Phase::Riding { .. }));
        host
    }

    fn alighting(boarded: Boarded) -> Self {
        let mut host = Self::riding(boarded);
        host.tick(T + 570 * S);
        host.tick(T + 660 * S);
        assert_eq!(host.phase(), &Phase::ConfirmAlighting { service: service("L2") });
        host
    }

    fn to_goal() -> Self {
        let mut host = Self::alighting(Boarded::AsAdvised);
        host.on(Event::ImOff);
        assert_eq!(host.phase(), &Phase::WalkToGoal);
        host
    }

    fn phase(&self) -> &Phase {
        self.journey.phase()
    }

    fn help(&self) -> Option<HelpReason> {
        match self.phase() {
            Phase::NeedsHelp { reason } => Some(*reason),
            _ => None,
        }
    }
}

/// `target method` per command, with `+` for a guided plan.
fn calls(commands: &[Command]) -> Vec<String> {
    let name = |c: &Command| {
        let target = match c.target {
            Target::SessionA => "a",
            Target::SessionB => "b",
            Target::Map => "map",
            Target::Host => "host",
        };
        let kind = c.payload["kind"].as_str().map(|k| format!(" {k}")).unwrap_or_default();
        format!("{target} {}{}{kind}", c.method, if c.payload["guidance"] == true { "+" } else { "" })
    };
    commands.iter().map(name).collect()
}

fn find<'c>(commands: &'c [Command], method: &str) -> &'c Value {
    &commands.iter().find(|c| c.method == method).unwrap_or_else(|| panic!("no {method} in {:?}", calls(commands))).payload
}

fn en(payload: &Value) -> &str {
    payload["text"]["en"].as_str().unwrap()
}

// ---- §8.1, row by row ----

#[test]
fn planning_to_walk_confirms_the_route_before_it_guides() {
    let mut host = Host::new(Profile::StepFree);
    assert_eq!(host.phase(), &Phase::Planning);
    assert_eq!(calls(&host.log), ["a route.costs", "b route.costs", "host prompt choose_service"]);
    let prompt = host.journey.open_prompt().unwrap();
    assert_eq!(prompt["services"][0]["service"], json!(service("L2")));
    assert_eq!(prompt["services"][0]["car"], json!(CarLabel::Number(2)));
    assert_eq!(prompt["too_tight"][0]["service"], json!(service("L1")));

    let out = host.on(Event::Choose(service("L2")));
    assert_eq!(calls(&out), ["a route.plan", "b route.plan", "a route.plan+", "a nav.start"]);
    for (plan, from, to) in [(&out[0], ENTRANCE, CAR_2), (&out[1], CAR_2, ENTRANCE), (&out[2], ENTRANCE, CAR_2)] {
        assert_eq!((&plan.payload["from"], &plan.payload["to"]), (&json!({ "node_id": from }), &json!({ "node_id": to })));
    }
    assert_eq!(host.phase(), &Phase::WalkToTrain { offer: service("L2") });
}

#[test]
fn a_service_that_cannot_be_caught_is_not_followed() {
    let mut host = Host::new(Profile::StepFree);
    for number in ["L1", "X1"] {
        host.on(Event::Choose(service(number)));
        assert_eq!(host.phase(), &Phase::Planning, "{number}");
    }
}

#[test]
fn arriving_at_the_waiting_point_is_on_platform() {
    let host = Host::on_platform();
    assert_eq!(host.phase(), &Phase::OnPlatform { offer: service("L2") });
}

#[test]
fn an_outage_at_b_moves_the_car_once_with_its_reason() {
    for platform in [false, true] {
        let mut host = if platform { Host::on_platform() } else { Host::walking(Profile::StepFree, "L2") };
        let phase = host.phase().clone();
        let out = host.overlay(Side::B, &["ev-b"]);
        assert_eq!(calls(&out), ["b route.costs", "a route.plan", "b route.plan", "host notify car_changed", "a route.plan+", "a nav.start"]);
        let notice = find(&out, "notify");
        assert_eq!((&notice["from"], &notice["car"], &notice["reason"]), (&json!(CarLabel::Number(2)), &json!(CarLabel::Number(6)), &json!("avoids_outage")));
        assert_eq!(en(notice), "a lift at Demo B is out of service");
        assert_eq!(out[4].payload["to"], json!({ "node_id": CAR_6 }));
        assert_eq!(host.phase(), &phase, "the phase stays");

        // The same news again, and time, say nothing more.
        assert_eq!(calls(&host.overlay(Side::B, &["ev-b"])).iter().filter(|c| c.contains("notify")).count(), 0);
        let now = host.now + 5 * S;
        assert!(calls(&host.tick(now)).is_empty());
    }
}

#[test]
fn a_moving_traveller_is_priced_again_at_most_every_5_s() {
    let mut host = Host::walking(Profile::StepFree, "L2");
    let moving = |host: &mut Host, node| calls(&host.walk(Side::A, WalkState::Walking, node, 120_000));
    host.tick(START + 10 * S);
    assert_eq!(moving(&mut host, 411), ["a route.costs"]);
    host.tick(START + 12 * S);
    assert!(moving(&mut host, 434).is_empty());
    assert_eq!(calls(&host.tick(START + 15 * S)), ["a route.costs"]);
}

#[test]
fn lost_slack_suggests_the_next_service_and_waits_for_a_tap() {
    let mut host = Host::walking(Profile::Fastest, "L1");
    // 118.9 s of walk at T+40 cannot make the cutoff of T+150.
    host.walk(Side::A, WalkState::Walking, ENTRANCE, 118_888);
    let out = host.tick(T + 40 * S);
    assert_eq!(calls(&out), ["host prompt next_service"]);
    let prompt = find(&out, "prompt");
    assert_eq!((&prompt["service"], &prompt["instead_of"]), (&json!(service("L2")), &json!(service("L1"))));
    assert_eq!(host.phase(), &Phase::WalkToTrain { offer: service("L1") }, "nothing moves without the tap");
    host.on(Event::Choose(service("L2")));
    assert_eq!(host.phase(), &Phase::WalkToTrain { offer: service("L2") });
    assert_eq!(host.journey.open_prompt(), None);
}

#[test]
fn boarding_is_asked_30_s_before_the_train() {
    let mut host = Host::on_platform();
    host.tick(T + 360 * S - 1);
    assert_eq!(host.phase(), &Phase::OnPlatform { offer: service("L2") });
    let out = host.tick(T + 360 * S);
    assert_eq!(calls(&out), ["host prompt boarding"]);
    assert_eq!(host.phase(), &Phase::ConfirmBoarding { offer: service("L2") });
}

#[test]
fn im_on_reads_the_stride_before_the_reset_and_follows_the_train() {
    let mut host = Host::boarding();
    let out = host.on(Event::ImOn(Boarded::AsAdvised));
    assert_eq!(calls(&out), ["a position.calibration", "a nav.end", "a position.reset", "map unmount", "map follow_train"]);
    let Phase::Riding { car: Some(car), .. } = host.phase() else { panic!("{:?}", host.phase()) };
    assert_eq!((car.k, car.k_b, car.label), (4, 4, CarLabel::Number(2)));
    assert_eq!(out[4].payload, json!({ "service": service("L2"), "k": 4, "span_m": 1200 }));
    assert_eq!(host.journey.snapshot(EngineClock::exact(host.now)).stride_milli, Some(1080));
}

#[test]
fn the_boarded_car_may_be_another_or_unknown() {
    for (boarded, k) in [(Boarded::Number(5), Some(1)), (Boarded::Number(9), None), (Boarded::Unknown, None)] {
        let host = Host::riding(boarded);
        let Phase::Riding { car, .. } = host.phase() else { unreachable!() };
        assert_eq!(car.as_ref().map(|c| c.k), k, "{boarded:?}");
    }
}

#[test]
fn not_on_after_all_works_until_b_is_mounted() {
    let mut host = Host::riding(Boarded::AsAdvised);
    let out = host.on(Event::NotOnAfterAll);
    assert_eq!(calls(&out), ["a position.calibration", "a position.pin", "host prompt boarding", "map mount", "map fly_to"]);
    assert_eq!(out[0].payload, json!({ "stride_milli": 1080 }));
    assert_eq!(out[1].payload["at"], json!({ "node_id": CAR_2 }));
    assert!(host.phase().service() == Some(&service("L2")) && !matches!(host.phase(), Phase::Riding { .. }));

    let mut host = Host::riding(Boarded::AsAdvised);
    host.tick(T + 570 * S);
    assert!(host.on(Event::NotOnAfterAll).is_empty(), "A's session is gone");
    assert!(matches!(host.phase(), Phase::Riding { .. }));
}

#[test]
fn a_missed_service_stays_out_for_good() {
    for mut host in [Host::walking(Profile::StepFree, "L2"), Host::on_platform(), Host::boarding()] {
        let out = host.on(Event::MissedIt);
        assert_eq!(host.phase(), &Phase::Planning);
        assert_eq!(host.journey.locked_out(), [service("L2")]);
        assert!(find(&out, "prompt")["services"].as_array().unwrap().iter().all(|o| o["service"] != json!(service("L2"))));
        host.on(Event::Choose(service("L2")));
        assert_eq!(host.phase(), &Phase::Planning);
        host.on(Event::Choose(service("L3")));
        assert_eq!(host.phase().service(), Some(&service("L3")));
    }
    let mut host = Host::riding(Boarded::AsAdvised);
    host.on(Event::MissedIt);
    assert!(matches!(host.phase(), Phase::Riding { .. }), "only before riding");
}

#[test]
fn wrong_train_and_got_off_early_stop_timing_and_offer_a_new_plan() {
    let station = Some(StationRef::new(demo::STATION_A).unwrap());
    for (event, reason) in
        [(Event::WrongTrain { station: station.clone() }, HelpReason::WrongTrain), (Event::GotOffEarly { station: station.clone() }, HelpReason::GotOffEarly)]
    {
        let mut host = Host::riding(Boarded::AsAdvised);
        let out = host.on(event);
        assert_eq!(calls(&out), ["host prompt new_plan"]);
        assert_eq!(out[0].payload["from"], json!(station));
        assert_eq!(host.help(), Some(reason));
        let later = calls(&host.tick(T + 660 * S));
        assert_eq!(later, ["host prompt new_plan"], "only the repeat: no alert and no arrival");
    }
}

#[test]
fn b_is_mounted_90_s_before_arrival_while_still_riding() {
    let mut host = Host::riding(Boarded::AsAdvised);
    assert!(host.tick(T + 570 * S - 1).is_empty());
    let out = host.tick(T + 570 * S);
    assert_eq!(calls(&out), ["host notify approaching", "map mount", "map fly_to"]);
    assert_eq!(out[1].payload, json!({ "station": "b", "drop_session": "a" }));
    assert_eq!(out[2].payload, json!({ "station": "b", "node_id": CAR_2 }));
    assert!(matches!(host.phase(), Phase::Riding { .. }));
    assert!(host.tick(T + 600 * S).is_empty(), "once");
}

#[test]
fn arrival_at_b_asks_and_waits() {
    let mut host = Host::riding(Boarded::AsAdvised);
    host.tick(T + 570 * S);
    assert_eq!(calls(&host.tick(T + 660 * S)), ["host prompt alighting"]);
    assert_eq!(host.phase(), &Phase::ConfirmAlighting { service: service("L2") });
    host.tick(T + 3_000 * S);
    assert_eq!(host.phase(), &Phase::ConfirmAlighting { service: service("L2") }, "no timer takes them off the train");
}

#[test]
fn im_off_seeds_the_stride_pins_the_door_and_guides() {
    let mut host = Host::alighting(Boarded::AsAdvised);
    let out = host.on(Event::ImOff);
    assert_eq!(calls(&out), ["b position.calibration", "b position.pin", "b route.plan", "b route.plan+", "b nav.start"]);
    assert_eq!(out[0].payload, json!({ "stride_milli": 1080 }));
    assert_eq!(out[1].payload["at"], json!({ "node_id": CAR_2 }));
    assert_eq!(out[3].payload["to"], json!({ "node_id": ENTRANCE }));
    assert_eq!(host.phase(), &Phase::WalkToGoal);
}

#[test]
fn an_unknown_car_asks_for_the_nearest_sign() {
    let mut host = Host::alighting(Boarded::Unknown);
    let out = host.on(Event::ImOff);
    assert_eq!(calls(&out), ["b position.calibration", "host prompt confirm_location"]);
    assert_eq!(en(&out[1].payload), "At Demo B, choose the nearest sign or exit");
    let out = host.on(Event::Located(Whereabouts::At { side: Side::B, place: Place::NodeId(CAR_6) }));
    assert_eq!(calls(&out), ["b position.pin", "b route.plan", "b route.plan+", "b nav.start"]);
    assert_eq!(out[0].payload["at"], json!({ "node_id": CAR_6 }));
}

#[test]
fn still_on_the_train_needs_help() {
    let mut host = Host::alighting(Boarded::AsAdvised);
    assert_eq!(calls(&host.on(Event::StillOnTrain)), ["host prompt new_plan"]);
    assert_eq!(host.help(), Some(HelpReason::StillOnTrain));
}

#[test]
fn arriving_at_the_goal_is_done() {
    let mut host = Host::to_goal();
    host.walk(Side::B, WalkState::Walking, CAR_2, 90_000);
    assert_eq!(host.phase(), &Phase::WalkToGoal);
    host.walk(Side::B, WalkState::Arrived, ENTRANCE, 0);
    assert_eq!(host.phase(), &Phase::Done);
    assert!(host.on(Event::ImOn(Boarded::AsAdvised)).is_empty(), "nothing follows");
}

#[test]
fn no_step_free_option_needs_staff_in_every_phase() {
    let before = [Host::new(Profile::StepFree), Host::walking(Profile::StepFree, "L2"), Host::on_platform(), Host::boarding()];
    for (i, mut host) in before.into_iter().enumerate() {
        let out = host.overlay(Side::B, &["ev-a", "ev-b"]);
        assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit), "{i}");
        assert_eq!(en(find(&out, "notify")), "There is no step-free way out of Demo B now. Ask the station staff");
        assert_eq!(calls(&out).contains(&"a nav.end".to_owned()), i > 0, "{i}: A's trip ends");
    }
    for mut host in [Host::riding(Boarded::AsAdvised), Host::riding(Boarded::Unknown), Host::alighting(Boarded::AsAdvised)] {
        let out = host.overlay(Side::B, &["ev-a", "ev-b"]);
        assert_eq!(calls(&out), ["b route.costs", "host notify help"]);
        assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit));
        assert_eq!(en(&out[1].payload), "There is no step-free way out of Demo B now. Stay on the train and contact staff");
    }
    let mut host = Host::to_goal();
    host.overlay(Side::B, &["ev-a", "ev-b"]);
    host.walk(Side::B, WalkState::Blocked, CAR_2, 0);
    assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit));

    let mut host = Host::walking(Profile::StepFree, "L2");
    let out = host.overlay(Side::A, &["ev-a", "ev-b"]);
    assert_eq!(host.help(), Some(HelpReason::NoStepFreeEntry));
    assert_eq!(en(find(&out, "notify")), "There is no step-free way to the platform at Demo A now. Ask the station staff");
}

// ---- the rest of §8 ----

#[test]
fn an_outage_while_riding_keeps_the_car() {
    let mut host = Host::riding(Boarded::AsAdvised);
    let phase = host.phase().clone();
    assert_eq!(calls(&host.overlay(Side::B, &["ev-b"])), ["b route.costs"], "car 2 still has a way out by the other lift");
    assert_eq!(host.phase(), &phase);
}

#[test]
fn an_unanswered_prompt_repeats_once_after_60_s() {
    let mut host = Host::boarding();
    assert!(host.tick(T + 420 * S - 1).iter().all(|c| c.payload["repeat"] != true));
    let out = host.tick(T + 420 * S);
    assert_eq!(out.iter().filter(|c| c.payload["repeat"] == true).count(), 1);
    let later: Vec<_> = (1..20).flat_map(|i| host.tick(T + (420 + 30 * i) * S)).collect();
    assert!(later.iter().all(|c| c.payload["repeat"] != true));
    assert_eq!(host.phase(), &Phase::ConfirmBoarding { offer: service("L2") });
}

#[test]
fn live_position_changes_the_words_not_the_phase() {
    let mut host = Host::boarding();
    assert_eq!(host.journey.open_prompt().unwrap()["state"], "expected", "L2 is between Prev and A");
    let mut behind = (*host.provider.live(&host.journey.plan().railway.clone()).unwrap()).clone();
    let l2 = behind.trains.iter_mut().find(|t| t.train_number.as_str() == "L2").unwrap();
    (l2.from, l2.to) = (0, None);
    assert_eq!(find(&host.transit(Some(Arc::new(behind))), "prompt")["state"], "reported_not_here_yet");
    let at_a = host.tick(T + 400 * S);
    assert_eq!(find(&at_a, "prompt")["state"], "expected");
    let left = host.tick(T + 480 * S);
    assert_eq!(find(&left, "prompt")["state"], "reported_left");
    assert_eq!(host.phase(), &Phase::ConfirmBoarding { offer: service("L2") });
    // Without any live data the prompt falls back to the plan.
    assert_eq!(find(&host.transit(None), "prompt")["state"], "expected");
}

#[test]
fn replies_to_an_old_revision_are_dropped() {
    let mut journey = Journey::new(plan(Profile::StepFree), Place::NodeId(ENTRANCE), data(A), data(B));
    let now = EngineClock::exact(START);
    let old = journey.on(Event::Tick, now);
    assert_eq!(calls(&old), ["a route.costs", "b route.costs"]);
    // One error makes a new plan; the other old reply is late now, good or bad.
    let error = |c: &Command| Event::Reply { id: c.id, revision: c.revision, reply: Err(ReplyError { code: "internal".into(), message: String::new() }) };
    let new = journey.on(error(&old[0]), now);
    assert_eq!(calls(&new), ["a route.costs", "b route.costs"]);
    assert!(new[0].revision > old[0].revision);
    let revision = journey.revision();
    for late in [error(&old[1]), error(&old[0]), Event::Reply { id: new[0].id, revision: old[0].revision, reply: Ok(json!({})) }] {
        assert!(journey.on(late, now).is_empty());
        assert_eq!((journey.revision(), journey.phase()), (revision, &Phase::Planning));
    }
}

#[test]
fn an_error_replans_once_and_then_needs_help() {
    for method in ["route.plan", "nav.start", "route.costs"] {
        // Ten outlast any number of calls in one plan: errors under one revision count once.
        for failures in [1, 10] {
            let mut host = Host::new(Profile::StepFree);
            host.failing = vec![method; failures];
            if method == "route.costs" {
                host.overlay(Side::B, &["ev-b"]);
            }
            host.on(Event::Choose(service("L2")));
            if failures == 1 {
                assert_eq!(host.phase(), &Phase::WalkToTrain { offer: service("L2") }, "{method}");
                assert!(host.failing.is_empty());
            } else {
                assert_eq!(host.help(), Some(HelpReason::Fault), "{method}");
            }
        }
    }
    for failures in [1, 2] {
        let mut host = Host::alighting(Boarded::AsAdvised);
        host.failing = vec!["position.pin"; failures];
        let out = host.on(Event::ImOff);
        assert_eq!(calls(&out).iter().filter(|c| *c == "b position.pin").count(), 2);
        assert_eq!(host.help(), (failures == 2).then_some(HelpReason::Fault));
    }
    // A map or stride call that fails does not stop a ride.
    let mut host = Host::boarding();
    host.failing = vec!["position.calibration", "nav.end", "unmount", "follow_train"];
    host.on(Event::ImOn(Boarded::AsAdvised));
    assert!(matches!(host.phase(), Phase::Riding { .. }));
}

#[test]
fn b_without_an_indoor_map_still_gets_the_ride() {
    let b = StationData { no_indoor_map: true, ..StationData::default() };
    let mut host = Host::open(Journey::new(plan(Profile::StepFree), Place::NodeId(ENTRANCE), data(A), b), START);
    host.on(Event::Choose(service("L2")));
    host.tick(T + 100 * S);
    let node = host.log.iter().rfind(|c| c.payload["guidance"] == true).unwrap().payload["to"]["node_id"].as_u64().unwrap() as u32;
    host.walk(Side::A, WalkState::Arrived, node, 0);
    host.tick(T + 400 * S);
    host.on(Event::ImOn(Boarded::Unknown));
    host.tick(T + 660 * S);
    let out = host.on(Event::ImOff);
    assert_eq!(calls(&out), ["host notify no_indoor_map"]);
    assert_eq!(host.phase(), &Phase::Done);
    assert!(host.log.iter().all(|c| c.target != Target::SessionB && c.method != "mount"));
}

// ---- independent review of b293a990 ----

fn notices(commands: &[Command], kind: &str) -> Vec<Value> {
    commands.iter().filter(|c| c.method == "notify" && c.payload["kind"] == kind).map(|c| c.payload.clone()).collect()
}

/// `Host::run` also checks that no route has steps.
#[test]
fn assisted_never_gets_stairs_or_escalators() {
    let mut host = Host::walking(Profile::Assisted, "L2");
    for command in host.log.iter().filter(|c| c.method.starts_with("route.")) {
        assert_eq!((&command.payload["profile"], &command.payload["min_width_m"]), (&json!("step_free"), &json!(0.75)));
    }
    // The margins stay those of Assisted: 75 s and walks x 1.5 leave no time for L1.
    let offers = host.journey.offers(EngineClock::exact(host.now)).unwrap();
    assert_eq!(offers.too_tight[0].key, service("L1"));
    assert_eq!(offers.offers[0].catch.cutoff, T + 345 * S);
    let out = host.overlay(Side::B, &["ev-a", "ev-b"]);
    assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit));
    assert!(calls(&out).iter().all(|c| !c.contains("route.plan")));

    let mut host = Host::walking(Profile::Assisted, "L2");
    host.overlay(Side::A, &["ev-a", "ev-b"]);
    assert_eq!(host.help(), Some(HelpReason::NoStepFreeEntry));
}

#[test]
fn a_door_closed_at_b_while_boarding_changes_the_car_in_time() {
    let mut host = Host::walking(Profile::Fastest, "L2");
    host.tick(T + 100 * S);
    host.walk(Side::A, WalkState::Arrived, CAR_2, 0);
    host.tick(T + 360 * S);
    assert_eq!(host.phase(), &Phase::ConfirmBoarding { offer: service("L2") });
    host.closed_at_b = vec![CAR_2];
    let out = host.overlay(Side::B, &["ev-b"]);
    let changed = notices(&out, "car_changed");
    assert_eq!(changed.len(), 1, "{:?}", calls(&out));
    assert_ne!(changed[0]["car"], json!(CarLabel::Number(2)));
    assert_eq!(host.phase(), &Phase::ConfirmBoarding { offer: service("L2") });
    let prompt = host.journey.open_prompt().unwrap();
    assert_eq!((&prompt["kind"], &prompt["car"]), (&json!("boarding"), &changed[0]["car"]));
    host.on(Event::ImOn(Boarded::AsAdvised));
    let Phase::Riding { car: Some(car), .. } = host.phase() else { panic!("{:?}", host.phase()) };
    assert_eq!(json!(car.label), changed[0]["car"]);
}

#[test]
fn a_door_closed_at_b_too_late_to_change_suggests_the_next_train() {
    // Step-free, no other door can be reached in the 75 s margin any more.
    let mut host = Host::boarding();
    host.closed_at_b = vec![CAR_2];
    let out = host.overlay(Side::B, &["ev-b"]);
    let prompt = find(&out, "prompt");
    assert_eq!((&prompt["kind"], &prompt["service"]), (&json!("next_service"), &json!(service("L3"))));
    assert!(en(prompt).starts_with("The way out from this door is closed at Demo B."), "{}", en(prompt));
    assert!(calls(&host.tick(T + 365 * S)).is_empty(), "the old question does not come back");
    host.on(Event::Choose(service("L3")));
    assert_eq!(host.phase().service(), Some(&service("L3")));
    assert!(!matches!(host.phase(), Phase::ConfirmBoarding { .. }));
}

#[test]
fn another_door_never_stands_in_for_the_boarded_one() {
    // Cut off while riding, or at the last prompt, with every other door open.
    for mut host in [Host::riding(Boarded::AsAdvised), Host::alighting(Boarded::AsAdvised)] {
        host.closed_at_b = vec![CAR_2];
        let out = host.overlay(Side::B, &["ev-b"]);
        assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit));
        assert!(en(find(&out, "notify")).ends_with("Stay on the train and contact staff"));
    }
    // Car 5 has no access point at B.
    let uncovered = face(B, |doc| doc["faces"][0]["access"].as_array_mut().unwrap().retain(|a| a["node_id"] != NODES_BY_K[1]));
    let b = StationData { face: Some(uncovered), platform: None, no_indoor_map: false };
    let mut host = Host::open(Journey::new(plan(Profile::StepFree), Place::NodeId(ENTRANCE), data(A), b), START);
    host.on(Event::Choose(service("L2")));
    host.tick(T + 100 * S);
    host.walk(Side::A, WalkState::Arrived, CAR_2, 0);
    host.tick(T + 400 * S);
    let out = host.on(Event::ImOn(Boarded::Number(5)));
    assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit), "{:?}", calls(&out));
}

#[test]
fn old_lift_data_is_reported_in_every_phase() {
    type Build = (&'static str, fn() -> Host);
    let builds: [Build; 7] = [
        ("planning", || Host::new(Profile::StepFree)),
        ("walk_to_train", || Host::walking(Profile::StepFree, "L2")),
        ("on_platform", Host::on_platform),
        ("confirm_boarding", Host::boarding),
        ("riding", || Host::riding(Boarded::AsAdvised)),
        ("confirm_alighting", || Host::alighting(Boarded::AsAdvised)),
        ("walk_to_goal", Host::to_goal),
    ];
    for (phase, build) in builds {
        let mut host = build();
        assert!(notices(&host.log, "lift_status").is_empty(), "{phase}: fresh so far");
        // The data ages 10 minutes at the present moment, to the millisecond.
        let generated = host.now - 600 * S;
        let age = |host: &mut Host, by: i64| {
            let fence = host.b.fence();
            let times = (Some(generated - by), Some(host.now + 3_600 * S));
            host.on(Event::Overlay { side: Side::B, fence, lift_out: false, generated_at_unix_ms: times.0, valid_until_unix_ms: times.1 })
        };
        assert!(notices(&age(&mut host, 0), "lift_status").is_empty(), "{phase}");
        host.now += 1;
        let elapsed = host.on(Event::Tick);
        let said = notices(&elapsed, "lift_status");
        assert_eq!(said.len(), 1, "{phase}: time alone is enough");
        assert_eq!((&said[0]["confirmed"], &said[0]["unconfirmed"]), (&json!(false), &json!(["b"])));
        assert_eq!(en(&said[0]), "Demo B: lift status not confirmed");
        assert_eq!(host.journey.unconfirmed_lifts(host.now), [Side::B]);
        assert_eq!(serde_json::to_value(host.phase()).unwrap()["kind"], phase);
        host.now += 1;
        assert!(notices(&host.on(Event::Tick), "lift_status").is_empty(), "{phase}: once");
        // A poll that changed nothing but the time is enough to trust it again.
        let polled = host.overlay(Side::B, &[]);
        assert_eq!(notices(&polled, "lift_status")[0]["confirmed"], true, "{phase}");
        // An undated overlay never counts.
        let fence = host.b.fence();
        let undated = host.on(Event::Overlay { side: Side::B, fence, lift_out: false, generated_at_unix_ms: None, valid_until_unix_ms: None });
        assert_eq!(notices(&undated, "lift_status").len(), 1, "{phase}");
    }
}

#[test]
fn lift_data_counts_for_the_stations_ahead_only() {
    let mut host = Host::boarding();
    let fence = host.a.fence();
    let old = host.on(Event::Overlay { side: Side::A, fence, lift_out: false, generated_at_unix_ms: None, valid_until_unix_ms: None });
    assert_eq!(notices(&old, "lift_status")[0]["unconfirmed"], json!(["a"]));
    let out = host.on(Event::ImOn(Boarded::AsAdvised));
    assert_eq!(notices(&out, "lift_status")[0]["confirmed"], true, "A is behind the traveller");
}

#[test]
fn a_stale_costs_reply_is_reported() {
    let mut journey = Journey::new(plan(Profile::StepFree), Place::NodeId(ENTRANCE), data(A), data(B));
    let now = EngineClock::exact(START);
    let asked = journey.on(Event::Tick, now);
    let rows: Vec<_> = NODES_BY_K.iter().map(|n| json!({ "node_id": n, "cost": { "duration_s": 100.0, "distance_m": 100.0 } })).collect();
    let reply = json!({ "fence": FENCE, "stale_overlay": true, "rows": rows });
    let out = journey.on(Event::Reply { id: asked[1].id, revision: asked[1].revision, reply: Ok(reply) }, now);
    assert_eq!(notices(&out, "lift_status")[0]["unconfirmed"], json!(["b"]));
    // Fresh in a reply, and then nothing more: 10 minutes at the longest.
    let mut journey = Journey::new(plan(Profile::StepFree), Place::NodeId(ENTRANCE), data(A), data(B));
    let asked = journey.on(Event::Tick, now);
    let reply = json!({ "fence": FENCE, "stale_overlay": false, "rows": rows });
    assert!(journey.on(Event::Reply { id: asked[1].id, revision: asked[1].revision, reply: Ok(reply) }, now).is_empty());
    assert!(journey.on(Event::Tick, EngineClock::exact(START + 600 * S)).is_empty());
    assert_eq!(notices(&journey.on(Event::Tick, EngineClock::exact(START + 600 * S + 1)), "lift_status").len(), 1);
    // Fastest does not depend on lifts.
    let mut host = Host::walking(Profile::Fastest, "L2");
    let fence = host.b.fence();
    assert!(host.on(Event::Overlay { side: Side::B, fence, lift_out: false, generated_at_unix_ms: None, valid_until_unix_ms: None }).is_empty());
}

fn with_notice(host: &Host, train: Option<&str>) -> Arc<LiveDoc> {
    let mut live = (*host.provider.live(&host.journey.plan().railway.clone()).unwrap()).clone();
    live.notices.push(Notice {
        kind: NoticeKind::Suspended,
        train_number: train.map(|t| service(t).train_number),
        text: Name { ja: "運転見合わせ".into(), en: None },
    });
    Arc::new(live)
}

#[test]
fn a_service_that_was_ended_is_never_guided_to() {
    for train in [None, Some("L2")] {
        // The list on the screen is older than the notice.
        let mut host = Host::new(Profile::StepFree);
        let live = with_notice(&host, train);
        host.transit(Some(live));
        let out = host.on(Event::Choose(service("L2")));
        assert_eq!(host.phase(), &Phase::Planning, "{train:?}");
        assert!(calls(&out).iter().all(|c| !c.contains("route.plan")), "{train:?}: {:?}", calls(&out));
        if train.is_none() {
            assert_eq!(en(host.journey.open_prompt().unwrap()), "Service on this line is suspended");
        }

        // The notice comes while the route is being confirmed.
        let mut host = Host::new(Profile::StepFree);
        let network = host.provider.network(&host.journey.plan().railway.clone(), ServiceDate::new(2030, 1, 1).unwrap()).unwrap();
        host.interrupt = Some(Event::Transit { networks: vec![network], live: Some(with_notice(&host, train)) });
        let out = host.on(Event::Choose(service("L2")));
        assert_eq!(host.phase(), &Phase::Planning, "{train:?}");
        assert!(calls(&out).iter().all(|c| c != "a route.plan+" && c != "a nav.start"), "{train:?}: {:?}", calls(&out));
    }
    let mut host = Host::walking(Profile::StepFree, "L2");
    let live = with_notice(&host, None);
    let out = host.transit(Some(live));
    assert_eq!(en(find(&out, "prompt")), "Service on this line is suspended");
}

#[test]
fn a_service_of_another_day_is_not_followed() {
    let mut tomorrow = demo_network_doc();
    tomorrow.service_date = ServiceDate::new(2030, 1, 2).unwrap();
    // Current already, as after midnight, but the earlier day still runs.
    let tomorrow = Arc::new(Network::new(tomorrow, DataMode::Demo).unwrap());
    let mut host = Host::new(Profile::StepFree);
    let today = host.provider.network(&host.journey.plan().railway.clone(), ServiceDate::new(2030, 1, 1).unwrap()).unwrap();
    host.on(Event::Transit { networks: vec![today, tomorrow.clone()], live: None });
    let key = ServiceKey { service_date: tomorrow.service_date(), ..service("L2") };
    let out = host.on(Event::Choose(key));
    assert_eq!(host.phase(), &Phase::Planning);
    assert!(calls(&out).iter().all(|c| !c.contains("route.plan")));
}

#[test]
fn guidance_repeats_the_confirmed_request() {
    let same = |out: &[Command], target: Target| {
        let plans: Vec<_> = out.iter().filter(|c| c.method == "route.plan" && c.target == target).collect();
        let [preview, guided] = plans[..] else { panic!("{:?}", calls(out)) };
        let mut expected = preview.payload.clone();
        expected["guidance"] = json!(true);
        assert_eq!(guided.payload, expected);
        guided.payload["from"].clone()
    };
    // The traveller walks on while the new door is being confirmed.
    let mut host = Host::walking(Profile::StepFree, "L2");
    // Not to the new door itself: that would need no guidance.
    host.interrupt = Some(Event::Walk { side: Side::A, node_id: Some(NODES_BY_K[3]), remaining_ms: 90 * S, state: WalkState::Walking });
    let out = host.overlay(Side::B, &["ev-b"]);
    assert_eq!(same(&out, Target::SessionA), json!({ "node_id": ENTRANCE }));

    let mut host = Host::alighting(Boarded::AsAdvised);
    host.interrupt = Some(Event::Walk { side: Side::B, node_id: Some(CAR_6), remaining_ms: 90 * S, state: WalkState::Walking });
    let out = host.on(Event::ImOff);
    assert_eq!(same(&out, Target::SessionB), json!({ "node_id": CAR_2 }));
}

#[test]
fn an_overlay_during_the_confirmation_at_b_confirms_again() {
    let mut host = Host::alighting(Boarded::AsAdvised);
    let fence = Fence { overlay_revision: host.b.fence().overlay_revision + 1, ..host.b.fence() };
    let fresh = Some(START + 3_600 * S);
    host.interrupt = Some(Event::Overlay { side: Side::B, fence, lift_out: false, generated_at_unix_ms: fresh, valid_until_unix_ms: fresh });
    let out = host.on(Event::ImOff);
    assert_eq!(calls(&out), ["b position.calibration", "b position.pin", "b route.plan", "b route.plan", "b route.plan+", "b nav.start"]);
}

#[test]
fn a_failed_mount_is_tried_again_and_then_reported() {
    let mount = |c: &String| c == "map mount";
    for failures in [1, 2] {
        let mut host = Host::riding(Boarded::AsAdvised);
        host.failing = vec!["mount"; failures];
        let out = host.tick(T + 570 * S);
        assert_eq!(calls(&out).iter().filter(|c| mount(c)).count(), 2, "{failures}");
        assert_eq!(notices(&out, "approaching").len(), 1, "one alert");
        let said = notices(&out, "map_failed");
        assert_eq!(said.len(), failures - 1);
        assert!(said.iter().all(|n| en(n) == "The indoor map of Demo B cannot be shown. Guidance goes on without it"));
        assert!(host.tick(T + 600 * S).is_empty(), "no third try");
        // Lifts still count, and guidance at B still works.
        host.tick(T + 660 * S);
        assert!(calls(&host.on(Event::ImOff)).contains(&"b nav.start".into()));
    }
    let mut host = Host::riding(Boarded::AsAdvised);
    host.failing = vec!["mount"; 2];
    host.tick(T + 570 * S);
    host.overlay(Side::B, &["ev-a", "ev-b"]);
    assert_eq!(host.help(), Some(HelpReason::NoStepFreeExit));
}

/// The host slept through the alert: mount and arrival come in one call, and the phase moves on before the mount is answered.
#[test]
fn a_mount_answered_too_late_is_not_lost() {
    for failures in [0, 1, 2] {
        let mut host = Host::riding(Boarded::AsAdvised);
        host.failing = vec!["mount"; failures];
        let out = host.tick(T + 700 * S);
        assert_eq!(host.phase(), &Phase::ConfirmAlighting { service: service("L2") });
        assert_eq!(calls(&out).iter().filter(|c| *c == "map mount").count(), failures.min(1) + 1, "{failures}");
        assert_eq!(notices(&out, "map_failed").len(), failures / 2);
    }
    // Here a slow host answers the mount only after the next phase has begun.
    let error = |c: &Command| Event::Reply { id: c.id, revision: c.revision, reply: Err(ReplyError { code: "internal".into(), message: String::new() }) };
    let mount = |out: &[Command]| out.iter().find(|c| c.method == "mount").cloned();
    let mut host = Host::riding(Boarded::AsAdvised);
    let first = mount(&host.journey.on(Event::Tick, EngineClock::exact(T + 570 * S))).unwrap();
    let now = EngineClock::exact(T + 660 * S);
    assert_eq!(mount(&host.journey.on(Event::Tick, now)), None, "still on its way");
    let second = mount(&host.journey.on(error(&first), now)).expect("tried again after the arrival");
    // "I'm off" makes a new revision: the mount is sent again, and the old reply is dropped.
    assert!(mount(&host.journey.on(Event::ImOff, now)).is_some());
    assert!(host.journey.on(error(&second), now).is_empty());
}

// ---- second review, of 42d75dca ----

/// `kind` of every prompt, in order.
fn prompts(commands: &[Command]) -> Vec<&str> {
    commands.iter().filter(|c| c.method == "prompt").map(|c| c.payload["kind"].as_str().unwrap()).collect()
}

#[test]
fn an_ended_service_never_asks_who_boarded() {
    for (train, alone, with_next) in [
        (None, "Service on this line is suspended", "Service on this line is suspended"),
        (Some("L2"), "This train is cancelled", "This train is cancelled. Take the next one, car 2?"),
    ] {
        // The notice comes on the platform, before the boarding prompt is due.
        let mut host = Host::on_platform();
        let live = with_notice(&host, train);
        assert_eq!(prompts(&host.transit(Some(live.clone()))), ["next_service"]);
        assert_eq!(en(host.journey.open_prompt().unwrap()), with_next);
        for at in [359, 360, 390, 425, 500] {
            host.now = T + at * S;
            let out = host.transit(Some(live.clone()));
            assert!(!prompts(&out).contains(&"boarding"), "{train:?} at T+{at}");
            assert_eq!(host.phase(), &Phase::OnPlatform { offer: service("L2") });
            assert_ne!(host.journey.open_prompt().unwrap()["kind"], "boarding");
        }

        // It comes while the prompt is open.
        let mut host = Host::boarding();
        let out = host.transit(Some(live.clone()));
        assert_eq!(prompts(&out), ["next_service"], "{train:?}");
        assert_eq!(en(host.journey.open_prompt().unwrap()), with_next);
        for at in [365, 420, 430, 500] {
            host.now = T + at * S;
            assert!(!prompts(&host.transit(Some(live.clone()))).contains(&"boarding"), "{train:?} at T+{at}: no update and no repeat");
        }
        // Withdrawn, it is asked again.
        let provided = host.provider.live(&host.journey.plan().railway.clone());
        assert_eq!(prompts(&host.transit(provided)), ["boarding"]);

        // It does not wait for prices either: here no session answers any more.
        let mut host = Host::boarding();
        let fence = Fence { overlay_revision: host.b.fence().overlay_revision + 1, ..host.b.fence() };
        let now = EngineClock::exact(host.now);
        let fresh = Some(START + 3_600 * S);
        host.journey.on(Event::Overlay { side: Side::B, fence, lift_out: true, generated_at_unix_ms: fresh, valid_until_unix_ms: fresh }, now);
        let network = host.provider.network(&host.journey.plan().railway.clone(), ServiceDate::new(2030, 1, 1).unwrap()).unwrap();
        let out = host.journey.on(Event::Transit { networks: vec![network], live: Some(live) }, now);
        assert_eq!(prompts(&out), ["next_service"]);
        assert_eq!(en(host.journey.open_prompt().unwrap()), alone);
    }
}

#[test]
fn a_cancelled_train_leads_to_the_next_one() {
    let mut host = Host::boarding();
    let live = with_notice(&host, Some("L2"));
    host.transit(Some(live));
    assert_eq!(host.journey.open_prompt().unwrap()["service"], json!(service("L3")));
    host.on(Event::Choose(service("L3")));
    assert_eq!(host.phase(), &Phase::OnPlatform { offer: service("L3") }, "the same door");
}

#[test]
fn a_late_im_on_keeps_the_stride() {
    // L2 reached B at T+660, and the traveller answers at T+700.
    let mut host = Host::boarding();
    host.tick(T + 700 * S);
    let out = host.on(Event::ImOn(Boarded::AsAdvised));
    assert_eq!(calls(&out)[..3], ["a position.calibration", "a nav.end", "a position.reset"]);
    assert_eq!(host.phase(), &Phase::ConfirmAlighting { service: service("L2") });
    assert_eq!(host.journey.snapshot(EngineClock::exact(host.now)).stride_milli, Some(1080));
    let out = host.on(Event::ImOff);
    assert_eq!((calls(&out)[0].as_str(), &out[0].payload), ("b position.calibration", &json!({ "stride_milli": 1080 })));
}

#[test]
fn a_slow_stride_reply_survives_the_arrival_and_a_fault() {
    let mut host = Host::boarding();
    let sent = host.journey.on(Event::ImOn(Boarded::AsAdvised), EngineClock::exact(T + 400 * S));
    let stride = sent.iter().find(|c| c.method == "position.calibration").unwrap().clone();
    // B's costs fail once, and the train arrives, before A has answered.
    let clock = EngineClock::exact(T + 500 * S);
    let fence = Fence { overlay_revision: host.b.fence().overlay_revision + 1, ..host.b.fence() };
    let fresh = Some(START + 3_600 * S);
    let out = host.journey.on(Event::Overlay { side: Side::B, fence, lift_out: false, generated_at_unix_ms: fresh, valid_until_unix_ms: fresh }, clock);
    let costs = out.iter().find(|c| c.method == "route.costs").unwrap();
    let error = Err(ReplyError { code: "internal".into(), message: String::new() });
    let again = host.journey.on(Event::Reply { id: costs.id, revision: costs.revision, reply: error }, clock);
    assert_eq!(calls(&again), ["b route.costs"]);
    let clock = EngineClock::exact(T + 660 * S);
    host.journey.on(Event::Tick, clock);
    assert_eq!(host.phase(), &Phase::ConfirmAlighting { service: service("L2") });
    let reply = Ok(json!({ "stride_milli": 1080, "samples": 7 }));
    host.journey.on(Event::Reply { id: stride.id, revision: stride.revision, reply }, clock);
    assert_eq!(host.journey.snapshot(clock).stride_milli, Some(1080));
}

// ---- restore ----

fn restore(saved: &JourneySnapshot, now: UnixMs) -> Result<Journey, RestoreError> {
    let text = serde_json::to_string(saved).unwrap();
    Journey::restore(serde_json::from_str(&text).unwrap(), data(A), data(B), EngineClock::exact(now))
}

#[test]
fn a_snapshot_holds_for_3_hours_and_no_position() {
    let host = Host::on_platform();
    let saved = host.journey.snapshot(EngineClock::exact(host.now));
    let text = serde_json::to_string(&saved).unwrap();
    assert!(!text.contains(&CAR_2.to_string()), "{text}");
    assert!(restore(&saved, host.now + RESTORE_MAX_MS).is_ok());
    assert_eq!(restore(&saved, host.now + RESTORE_MAX_MS + 1).unwrap_err(), RestoreError::Expired);
    assert_eq!(restore(&saved, host.now - 3_600 * S).unwrap_err(), RestoreError::Expired, "saved in the future");
}

#[test]
fn restoring_before_the_ride_plans_again_from_a_confirmed_place() {
    let mut host = Host::on_platform();
    host.on(Event::MissedIt);
    host.on(Event::Choose(service("L3")));
    let saved = host.journey.snapshot(EngineClock::exact(host.now));
    let mut host = Host::open(restore(&saved, T + 200 * S).unwrap(), T + 200 * S);
    assert!(host.journey.revision() > saved.revision);
    assert_eq!(host.phase(), &Phase::Planning);
    assert!(calls(&host.log).iter().all(|c| c == "host prompt confirm_location"));
    assert!(host.on(Event::Choose(service("L3"))).is_empty(), "nothing before the place is known");
    let out = host.on(Event::Located(Whereabouts::At { side: Side::A, place: Place::NodeId(ENTRANCE) }));
    assert!(calls(&out).contains(&"a route.costs".into()));
    assert_eq!(host.journey.locked_out(), [service("L2")]);
}

#[test]
fn restoring_a_ride_never_skips_ahead() {
    for mut host in [Host::riding(Boarded::AsAdvised), Host::alighting(Boarded::AsAdvised)] {
        let saved = host.journey.snapshot(EngineClock::exact(host.now));
        // Long after the arrival at B.
        host = Host::open(restore(&saved, T + 1_000 * S).unwrap(), T + 1_000 * S);
        assert!(calls(&host.log).iter().all(|c| c == "host prompt confirm_location"));
        assert!(matches!(host.phase(), Phase::Riding { .. }));
        host.on(Event::ImOff);
        assert!(matches!(host.phase(), Phase::Riding { .. }));

        let soon = saved.saved_at_unix_ms + S;
        let mut on = Host::open(restore(&saved, soon).unwrap(), soon);
        assert_eq!(calls(&on.on(Event::Located(Whereabouts::OnTrain)))[0], "map follow_train");
        // Still a ride at T+401, and the same question as before at T+661.
        assert_eq!(matches!(on.phase(), Phase::ConfirmAlighting { .. }), soon > T + 660 * S);

        let out = host.on(Event::Located(Whereabouts::At { side: Side::B, place: Place::NodeId(CAR_6) }));
        assert_eq!(calls(&out), ["b position.calibration", "b position.pin", "b route.plan", "map mount", "map fly_to", "b route.plan+", "b nav.start"]);
        assert_eq!(out[0].payload, json!({ "stride_milli": 1080 }));
        assert_eq!(host.phase(), &Phase::WalkToGoal);
    }
}

// ---- random events ----

/// `Host::run` checks every StepFree route for stairs and escalators.
#[test]
fn random_events_keep_the_promises() {
    let (mut rides, mut late, mut ends) = (0, 0, std::collections::BTreeSet::new());
    for seed in 1..=400u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let profile = [Profile::StepFree, Profile::StepFree, Profile::Assisted, Profile::Fastest][rng.below(4) as usize];
        let mut host = Host::new(profile);
        // The train a notice ended, or "" for the whole line.
        let mut notice: Option<&str> = None;
        for _ in 0..60 {
            let before = host.phase().clone();
            let locked = host.journey.locked_out().to_vec();
            let revision = host.journey.revision();
            if rng.chance(4) {
                host.failing.push(["route.plan", "route.costs", "nav.start", "position.pin", "mount"][rng.below(5) as usize]);
            }
            let node = NODES_BY_K[rng.below(6) as usize];
            let side = if rng.chance(50) { Side::A } else { Side::B };
            let mut im_on = false;
            match rng.below(20) {
                0..=4 => {
                    if rng.chance(15) {
                        notice = [None, None, Some(""), Some("L1"), Some("L2")][rng.below(5) as usize];
                    }
                    host.now += rng.below(90) as i64 * S;
                    host.provider.advance(host.now);
                    let live = match notice {
                        None => host.provider.live(&host.journey.plan().railway.clone()),
                        Some(train) => Some(with_notice(&host, (!train.is_empty()).then_some(train))),
                    };
                    host.transit(live);
                }
                5..=7 => {
                    host.on(Event::Choose(service(["L1", "L2", "L3", "X1"][rng.below(4) as usize])));
                }
                8 => {
                    let outages: &[&str] = [&[][..], &["ev-a"], &["ev-b"], &["ev-a", "ev-b"]][[0, 1, 2, 0, 1, 2, 3][rng.below(7) as usize]];
                    if side == Side::B {
                        host.closed_at_b = NODES_BY_K.into_iter().filter(|_| rng.chance(15)).collect();
                    }
                    host.overlay(side, outages);
                }
                9 | 10 => {
                    host.walk(side, WalkState::Walking, node, rng.below(200) as i64 * S);
                }
                11 | 12 => {
                    host.walk(side, WalkState::Arrived, node, 0);
                }
                13 | 14 => {
                    im_on = true;
                    host.on(Event::ImOn([Boarded::AsAdvised, Boarded::Number(rng.below(8) as u8), Boarded::Unknown][rng.below(3) as usize]));
                }
                15 => {
                    host.on(if rng.chance(50) { Event::NotOnAfterAll } else { Event::MissedIt });
                }
                16 | 17 => {
                    host.on(Event::ImOff);
                }
                18 => {
                    let place = Place::NodeId(node);
                    host.on(Event::Located(if rng.chance(50) { Whereabouts::OnTrain } else { Whereabouts::At { side, place } }));
                }
                _ => {
                    // Any earlier command answered again, most often under an old revision.
                    let old = host.log[rng.below(host.log.len() as u64) as usize].clone();
                    if old.revision < revision {
                        late += 1;
                        let reply =
                            if rng.chance(50) { Ok(json!({ "outcome": "no_route" })) } else { Err(ReplyError { code: "late".into(), message: String::new() }) };
                        let out = host.journey.on(Event::Reply { id: old.id, revision: old.revision, reply }, EngineClock::exact(host.now));
                        assert!(out.iter().all(|c| c.method == "prompt" || c.method == "route.costs"), "{:?}", calls(&out));
                        assert_eq!((host.phase(), host.journey.revision()), (&before, revision), "seed {seed}: an old reply did something");
                        for command in out {
                            let reply = host.run(&command);
                            host.journey.on(Event::Reply { id: command.id, revision: command.revision, reply }, EngineClock::exact(host.now));
                        }
                    }
                }
            }
            if let (Some(train), Some(open)) = (notice, host.journey.open_prompt()) {
                assert!(
                    open["kind"] != "boarding" || (!train.is_empty() && open["service"]["train_number"] != train),
                    "seed {seed}: an ended service asks who boarded"
                );
            }
            let riding = |p: &Phase| matches!(p, Phase::Riding { .. } | Phase::ConfirmAlighting { .. });
            if riding(host.phase()) && !riding(&before) {
                assert!(im_on && matches!(before, Phase::ConfirmBoarding { .. }), "seed {seed}: on a train without \"I'm on\"");
                rides += 1;
            }
            assert!(host.journey.locked_out().starts_with(&locked));
            assert!(host.phase().service().is_none_or(|s| s.train_number.as_str() != "X1" && !host.journey.locked_out().contains(s)));
            assert!(host.journey.revision() >= revision);
        }
        ends.insert(match host.phase() {
            Phase::NeedsHelp { reason } => format!("{reason:?}"),
            phase => serde_json::to_value(phase).unwrap()["kind"].as_str().unwrap().to_owned(),
        });
    }
    println!("{rides} rides, {late} late replies, ends: {ends:?}");
    assert!(rides > 20 && late > 100 && ends.contains("done") && ends.contains("NoStepFreeExit"), "the walk reaches the whole table");
}
