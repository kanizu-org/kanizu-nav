//! The §12 demo end to end: the scripted provider's timeline, and car choice
//! priced by real `NavSession::walk_costs` tables on Slice 0.1's two stations.
mod common;

use std::sync::Arc;
use std::time::Instant;

use common::*;
use knz_core::routing::CostQuery;
use knz_core::testkit::{rfc3339, NOW_MS};
use knz_core::{NavSession, Profile, RouteRequest};
use knz_transit::calibration::Calibration;
use knz_transit::car::{CarAdvice, CarLabel, CostError, NoCarReason, PickReason};
use knz_transit::ids::{RailDirection, RailwayId, ServiceDate, StationRef, UnixMs};
use knz_transit::live::LiveStatus;
use knz_transit::offers::{offers, OfferQuery, Offers, PlatformWalk, StationSide};
use knz_transit::provider::{demo, demo_network_doc, LivePush, PushedProvider};
use knz_transit::{DataMode, DocError, EngineClock, ScriptedProvider, SideCosts, TransitDataProvider};
use serde_json::{json, Value};

const T: UnixMs = demo::T_UNIX_MS;
const S: i64 = 1000;

fn ids() -> (RailwayId, RailDirection, ServiceDate) {
    (RailwayId::new(demo::RAILWAY).unwrap(), RailDirection::new(demo::EASTBOUND).unwrap(), ServiceDate::new(2030, 1, 1).unwrap())
}

fn positions(provider: &ScriptedProvider, now: UnixMs) -> Vec<(String, u16, Option<u16>)> {
    let mut provider = provider.clone();
    provider.advance(now);
    let live = provider.live(&ids().0).unwrap();
    live.trains.iter().map(|t| (t.train_number.to_string(), t.from, t.to)).collect()
}

fn p(number: &str, from: u16, to: Option<u16>) -> (String, u16, Option<u16>) {
    (number.into(), from, to)
}

#[test]
fn scripted_provider_follows_the_demo_timeline() {
    assert_eq!(T, NOW_MS, "T is the testkit's fixed now, 09:00:00 JST on 2030-01-01");
    assert_eq!(rfc3339(demo::CLOCK_START_UNIX_MS), "2029-12-31T23:59:00.000Z");
    let provider = ScriptedProvider::new();
    let (railway, _, date) = ids();
    assert!(provider.network(&railway, date).is_some());
    assert!(provider.network(&railway, ServiceDate::new(2030, 1, 2).unwrap()).is_none());
    assert!(provider.network(&RailwayId::new("odpt.Railway:Synthetic.Cross").unwrap(), date).is_none());

    // Prev = 0, A = 1, B = 2, Next = 3. X1 passes B; L1 runs 60 s late.
    assert_eq!(positions(&provider, demo::CLOCK_START_UNIX_MS), [p("X1", 0, Some(1)), p("L1", 0, Some(1))]);
    assert_eq!(positions(&provider, T + 100 * S), [p("X1", 1, None), p("L1", 0, Some(1)), p("L2", 0, None)]);
    assert_eq!(positions(&provider, T + 200 * S), [p("X1", 1, Some(3)), p("L1", 0, Some(1)), p("L2", 0, Some(1))]);
    assert_eq!(positions(&provider, T + 220 * S), [p("X1", 1, Some(3)), p("L1", 1, None), p("L2", 0, Some(1))]);
    assert_eq!(positions(&provider, T + 500 * S)[..2], [p("L1", 2, None), p("L2", 1, Some(2))]);

    let mut provider = provider;
    let mut last_seq = 0;
    for now in (demo::CLOCK_START_UNIX_MS..T + 1_500 * S).step_by(7_000) {
        provider.advance(now);
        let live = provider.live(&railway).unwrap();
        assert!(live.live_seq >= last_seq);
        last_seq = live.live_seq;
        for t in &live.trains {
            assert!(t.observed_at_unix_ms <= now && now - t.observed_at_unix_ms < demo::POLL_MS);
            let l1 = t.train_number.as_str() == "L1";
            assert_eq!(t.delay_s, Some(if l1 { 60 } else { 0 }));
            assert!(t.train_number.as_str() != "X1" || (t.from != 2 && t.to != Some(2)), "X1 passes B");
        }
    }
}

#[test]
fn pushed_provider_checks_what_it_keeps() {
    let network = serde_json::to_vec(&demo_network_doc()).unwrap();
    let mut production = PushedProvider::new(DataMode::Production);
    assert_eq!(production.push_network(&network).unwrap_err(), DocError::SyntheticRefused);
    let demo_live = serde_json::to_string(&knz_transit::provider::demo_live_doc(T)).unwrap();
    assert_eq!(production.push_live(demo_live.as_bytes()).unwrap_err(), DocError::SyntheticRefused);
    assert!(production.live(&ids().0).is_none());
    assert_eq!(production.push_live(demo_live.replace(":Synthetic.", ":Example.").as_bytes()).unwrap(), LivePush::Accepted);
    let mut pushed = PushedProvider::new(DataMode::Demo);
    pushed.push_network(&network).unwrap();
    let (railway, _, date) = ids();
    assert_eq!(pushed.network(&railway, date).unwrap().doc(), &demo_network_doc());
    let live = |now| serde_json::to_vec(&knz_transit::provider::demo_live_doc(now)).unwrap();
    assert_eq!(pushed.push_live(&live(T)).unwrap(), LivePush::Accepted);
    assert_eq!(pushed.push_live(&live(T - 40 * S)).unwrap(), LivePush::Older);
    assert_eq!(pushed.live(&railway).unwrap().generated_at_unix_ms, T);
    pushed.advance(T + 1_000 * S);
    assert_eq!(pushed.live(&railway).unwrap().generated_at_unix_ms, T);
    assert!(pushed.push_live(b"{\"schema\":\"transit-live.v1\"}").is_err());
}

/// One station: its session, its checked calibration, and the entrance both walks use.
struct Station {
    session: NavSession,
    calibration: Calibration,
    entrance: u32,
    station: StationRef,
}

impl Station {
    fn open(id: &str, station: &str, now: UnixMs) -> Self {
        let pkg = package(id);
        let session = NavSession::new(pkg.clone());
        let calibration = validate_json(id, &calibration_json(id), DataMode::Demo);
        let entrance = pkg.graph().node_index(100).unwrap();
        let mut s = Self { session, calibration, entrance, station: StationRef::new(station).unwrap() };
        s.set_outages(id, &[], now);
        s
    }

    fn set_outages(&mut self, id: &str, outages: &[&str], now: UnixMs) {
        let outages: Vec<Value> = outages.iter().map(|asset| json!({"asset_id": asset, "status": "out_of_service"})).collect();
        let overlay = json!({"station_id": id, "generated_at": rfc3339(now), "valid_until": rfc3339(now + 600_000), "outages": outages});
        assert!(self.session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap().applied);
    }

    /// `route.costs` at this station: entrance to each door at A, each door to the entrance at B.
    fn costs(&mut self, profile: Profile, boarding: bool, now: UnixMs) -> SideCosts {
        let face = &self.calibration.faces[0];
        let targets = face.access_nodes();
        let request = RouteRequest::new(0, 0, profile);
        let query = if boarding { CostQuery::ToEach { from: self.entrance, targets } } else { CostQuery::FromEach { origins: targets, to: self.entrance } };
        let table = self.session.walk_costs(query, &request, now).unwrap();
        SideCosts::new(face, &table, self.session.fence()).unwrap()
    }
}

fn side<'s>(s: &'s Station, costs: &'s SideCosts, outage: bool) -> StationSide<'s> {
    StationSide {
        station: &s.station,
        face: s.calibration.faces.first(),
        costs: Some(costs),
        fence: s.session.fence(),
        outage,
        platform_walk: PlatformWalk::NotPriced,
    }
}

struct Plan {
    a: Station,
    b: Station,
    provider: ScriptedProvider,
    networks: Vec<Arc<knz_transit::Network>>,
}

impl Plan {
    fn new(now: UnixMs) -> Self {
        let mut provider = ScriptedProvider::new();
        provider.advance(now);
        let (railway, _, date) = ids();
        let networks = vec![provider.network(&railway, date).unwrap()];
        Self { a: Station::open(A, demo::STATION_A, now), b: Station::open(B, demo::STATION_B, now), provider, networks }
    }

    fn offers(&self, profile: Profile, costs: (&SideCosts, &SideCosts), b_outage: bool, now: UnixMs) -> Result<Offers, CostError> {
        let (railway, direction, _) = ids();
        let live = self.provider.live(&railway);
        let q = OfferQuery {
            clock: EngineClock::exact(now),
            profile,
            assistance_lead_ms: 0,
            railway: &railway,
            direction: &direction,
            a: side(&self.a, costs.0, false),
            b: side(&self.b, costs.1, b_outage),
            networks: &self.networks,
            live: live.as_deref(),
            locked_out: &[],
            active_walk: None,
            facility: &[],
            refused: &[],
        };
        offers(&q)
    }
}

fn first(out: &Offers) -> (&str, CarLabel, PickReason) {
    let offer = &out.offers[0];
    let CarAdvice::One(pick) = &offer.car.advice else { panic!("{:?}", offer.car.advice) };
    (offer.key.train_number.as_str(), pick.label, pick.reason)
}

fn numbers(list: &[knz_transit::offers::Offer]) -> Vec<&str> {
    list.iter().map(|o| o.key.train_number.as_str()).collect()
}

#[test]
fn step_free_takes_l2_car_2_then_car_6_after_the_outage() {
    let now = demo::CLOCK_START_UNIX_MS;
    let mut plan = Plan::new(now);
    let costs_a = plan.a.costs(Profile::StepFree, true, now);
    let costs_b = plan.b.costs(Profile::StepFree, false, now);
    // Golden walks from Slice 0.1 (cars 6 to 1 are k = 0 to 5; access order is by s).
    assert_eq!(costs_a.access_ms(), [153_298, 137_298, 153_298, 168_994, 184_994, 200_994].map(Some));
    assert_eq!(costs_b.access_ms(), costs_a.access_ms());

    let out = plan.offers(Profile::StepFree, (&costs_a, &costs_b), false, now).unwrap();
    assert_eq!(first(&out), ("L2", CarLabel::Number(2), PickReason::StepFreeLift));
    assert_eq!((numbers(&out.offers), numbers(&out.too_tight)), (vec!["L2", "L3"], vec!["L1"]));
    let l2 = &out.offers[0];
    assert_eq!(l2.car.advice.guidance_pick().unwrap().tier, knz_transit::Tier::CalibratedFused);
    assert_eq!(l2.live, LiveStatus::TimetableFallback, "L2 is not reported before T+60");
    assert_eq!(l2.finish, T + 660 * S + 15 * S + 137_298);
    // ready_hi = T−60 + 1.5 × 137.298 s; cutoff = T+420 − 75 s.
    assert_eq!((l2.catch.ready_hi, l2.catch.cutoff), (now + 205_947, T + 345 * S));
    assert_eq!(out.too_tight[0].car.advice, CarAdvice::None(NoCarReason::NoCatchableCar));

    // ev-b at B goes out while the traveller is still at A.
    let before = plan.b.session.fence();
    plan.b.set_outages(B, &["ev-b"], now + 5 * S);
    assert!(plan.b.session.fence() > before);
    let stale = plan.offers(Profile::StepFree, (&costs_a, &costs_b), true, now + 5 * S);
    assert!(matches!(stale, Err(CostError::StaleFence { .. })), "old B costs are refused");
    let costs_b = plan.b.costs(Profile::StepFree, false, now + 5 * S);
    let out = plan.offers(Profile::StepFree, (&costs_a, &costs_b), true, now + 5 * S).unwrap();
    assert_eq!(first(&out), ("L2", CarLabel::Number(6), PickReason::AvoidsOutage));
    assert!(out.offers[0].catch.catchable);

    // Both lifts at B out: no step-free exit, so nothing is offered. Never stairs.
    plan.b.set_outages(B, &["ev-b", "ev-a"], now + 10 * S);
    let costs_b = plan.b.costs(Profile::StepFree, false, now + 10 * S);
    let out = plan.offers(Profile::StepFree, (&costs_a, &costs_b), true, now + 10 * S).unwrap();
    assert!(out.offers.is_empty());
    assert_eq!(out.step_free_blocked, Some(NoCarReason::NoStepFreeExit));
}

#[test]
fn fastest_takes_l1_car_2_and_falls_back_to_l2_when_slow() {
    let now = demo::CLOCK_START_UNIX_MS;
    let mut plan = Plan::new(now);
    let costs_a = plan.a.costs(Profile::Fastest, true, now);
    let costs_b = plan.b.costs(Profile::Fastest, false, now);
    let out = plan.offers(Profile::Fastest, (&costs_a, &costs_b), false, now).unwrap();
    assert_eq!(first(&out), ("L1", CarLabel::Number(2), PickReason::ShortestExit));
    assert_eq!(numbers(&out.offers), ["L1", "L2", "L3"]);
    let l1 = &out.offers[0];
    assert_eq!((l1.live, l1.delay_s), (LiveStatus::LiveMatched, Some(60)));
    // Shown with the delay, caught against the printed time.
    assert_eq!((l1.estimated_departure_a, l1.scheduled_departure_a, l1.catch.cutoff), (T + 240 * S, T + 180 * S, T + 150 * S));
    assert_eq!(l1.car.advice.guidance_pick().unwrap().walk_a_ms, 118_888);

    // The traveller pauses: at T+40 with the whole walk still ahead, L1 is too tight.
    let later = T + 40 * S;
    plan.provider.advance(later);
    let out = plan.offers(Profile::Fastest, (&costs_a, &costs_b), false, later).unwrap();
    assert_eq!(first(&out).0, "L2");
    assert_eq!(numbers(&out.too_tight), ["L1"]);
}

/// SPEC §13 sanity check: `transit.offers` with 10 cars, 3 formations and 3 services.
#[test]
fn offers_latency() {
    let now = demo::CLOCK_START_UNIX_MS;
    let mut plan = Plan::new(now);
    let formations = |doc: &mut Value| {
        let f = doc["faces"][0]["formations"].as_array_mut().unwrap();
        let mut eight = f[0].clone();
        eight["formation_id"] = json!("synthetic-8");
        eight["cars"] = json!(8);
        eight["car_pitch_mm"] = json!(18_000);
        eight["numbers_front_to_back"] = json!([8, 7, 6, 5, 4, 3, 2, 1]);
        eight["wheelchair_k"] = json!([1, 6]);
        let mut ten = eight.clone();
        ten["formation_id"] = json!("synthetic-10");
        ten["cars"] = json!(10);
        ten["car_pitch_mm"] = json!(15_000);
        ten["nose_s_mm"] = json!(150_000);
        ten["numbers_front_to_back"] = json!([10, 9, 8, 7, 6, 5, 4, 3, 2, 1]);
        f.push(eight);
        f.push(ten);
    };
    for (station, id) in [(&mut plan.a, A), (&mut plan.b, B)] {
        let mut doc = calibration_json(id);
        formations(&mut doc);
        station.calibration = validate_json(id, &doc, DataMode::Demo);
        assert_eq!(station.calibration.faces[0].face().formations.len(), 3);
    }
    let costs_a = plan.a.costs(Profile::StepFree, true, now);
    let costs_b = plan.b.costs(Profile::StepFree, false, now);
    let out = plan.offers(Profile::StepFree, (&costs_a, &costs_b), false, now).unwrap();
    assert!(matches!(out.offers[0].car.advice, CarAdvice::ByFormation(ref picks) if picks.len() == 3));

    let runs = 2_000;
    let mut times: Vec<f64> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            std::hint::black_box(plan.offers(Profile::StepFree, (&costs_a, &costs_b), false, now).unwrap());
            start.elapsed().as_secs_f64() * 1e6
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!("transit offers, 10 cars x 3 formations x 4 services: median {:.1} us, p99 {:.1} us ({runs} runs)", times[runs / 2], times[runs * 99 / 100]);
}
