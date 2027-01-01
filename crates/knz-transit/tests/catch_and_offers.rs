//! Catch math, clock, data age and offers (SPEC §4.4, §6).
mod common;

use std::sync::{Arc, LazyLock};

use knz_core::{Fence, Profile};
use knz_transit::car::{ActiveWalk, CostError, NoCarReason};
use knz_transit::catch::{catch, observed_bound, scheduled_departure_ms, walk_hi_ms, CatchInput, ClockSample, EngineClock, UNSAMPLED_UNCERTAINTY_MS};
use knz_transit::ids::{RailDirection, RailwayId, ServiceKey, StationRef, TrainNumber, UnixMs};
use knz_transit::live::{match_train, LiveDoc, LiveStatus, LiveTrain, Notice, NoticeKind, TrainMatch, UpstreamStatus};
use knz_transit::network::{Network, NetworkDoc};
use knz_transit::offers::{offers, OfferQuery, OfferStatus, Offers, PlatformWalk, StationSide};
use knz_transit::provider::{demo, demo_live_doc, demo_network_doc};
use knz_transit::{CarAdvice, DataMode, SideCosts, ValidFace};
use serde_json::{json, Value};

const T: UnixMs = demo::T_UNIX_MS;
static RAILWAY: LazyLock<RailwayId> = LazyLock::new(|| RailwayId::new(demo::RAILWAY).unwrap());
static EASTBOUND: LazyLock<RailDirection> = LazyLock::new(|| RailDirection::new(demo::EASTBOUND).unwrap());
const S: i64 = 1000;

fn network() -> Arc<Network> {
    Arc::new(Network::new(demo_network_doc(), DataMode::Demo).unwrap())
}

fn service<'n>(network: &'n Network, number: &str) -> &'n knz_transit::network::Service {
    network.services().iter().find(|s| s.train_number.as_str() == number).unwrap()
}

fn train(number: &str, from: u16, to: Option<u16>, delay_s: Option<i32>, observed: UnixMs) -> LiveTrain {
    LiveTrain {
        train_number: TrainNumber::new(number).unwrap(),
        direction: RailDirection::new(demo::EASTBOUND).unwrap(),
        from,
        to,
        delay_s,
        cars: None,
        observed_at_unix_ms: observed,
        valid_until_unix_ms: observed + 300 * S,
    }
}

fn live(trains: Vec<LiveTrain>) -> LiveDoc {
    LiveDoc {
        schema: Default::default(),
        railway: RailwayId::new(demo::RAILWAY).unwrap(),
        live_seq: 1,
        generated_at_unix_ms: T,
        upstream: UpstreamStatus::Ok,
        notices: Vec::new(),
        trains,
    }
}

/// L1 leaves A at T+180 and L2 at T+420 (§12).
fn scheduled(number: &str) -> UnixMs {
    let net = network();
    let s = service(&net, number);
    scheduled_departure_ms(&net, s.stops[s.stop_pos(1).unwrap()].departure_s.unwrap())
}

fn input(now: UnixMs, profile: Profile, walk_a_hi_ms: i64, number: &str, bound: Option<UnixMs>) -> CatchInput {
    CatchInput {
        now,
        profile,
        walk_a_hi_ms,
        assistance_lead_ms: 0,
        clock_uncertainty_ms: 0,
        scheduled_departure_ms: scheduled(number),
        observed_bound: bound,
        closed: false,
    }
}

/// `(ready_hi, cutoff, slack, catchable)` in seconds relative to T.
fn rel(c: knz_transit::Catch) -> (i64, i64, i64, bool) {
    ((c.ready_hi - T) / S, (c.cutoff - T) / S, c.slack_ms / S, c.catchable)
}

#[test]
fn catch_vectors() {
    assert_eq!((scheduled("L1") - T) / S, 180);
    assert_eq!((scheduled("L2") - T) / S, 420);
    // Fastest, at T, walk_hi 115: L1 catchable, slack 35.
    assert_eq!(rel(catch(&input(T, Profile::Fastest, 115 * S, "L1", None))), (115, 150, 35, true));
    // Fastest, at T+120, remaining_hi 80: L1 not catchable, slack −50. L2: cutoff 390, slack 190.
    assert_eq!(rel(catch(&input(T + 120 * S, Profile::Fastest, 80 * S, "L1", None))), (200, 150, -50, false));
    assert_eq!(rel(catch(&input(T + 120 * S, Profile::Fastest, 80 * S, "L2", None))), (200, 390, 190, true));
    // StepFree, at T, walk_hi 115: L1 not catchable (cutoff 105). L2: cutoff 345, slack 230.
    assert_eq!(rel(catch(&input(T, Profile::StepFree, 115 * S, "L1", None))), (115, 105, -10, false));
    assert_eq!(rel(catch(&input(T, Profile::StepFree, 115 * S, "L2", None))), (115, 345, 230, true));

    let net = network();
    let l1 = service(&net, "L1");
    let a_pos = l1.stop_pos(1).unwrap();
    // L1 600 s late, seen at Prev (`to: null`) at T+300; run Prev → A is 270 s.
    let at_prev = train("L1", 0, None, Some(600), T + 300 * S);
    let bound = observed_bound(l1, a_pos, &at_prev, at_prev.locate(l1).unwrap(), T + 300 * S).unwrap();
    assert_eq!((bound - T) / S, 469);
    assert_eq!((catch(&input(T + 300 * S, Profile::Fastest, 0, "L1", Some(bound))).cutoff - T) / S, 439);
    // The same, seen between Prev and A: the bound starts at A.
    let between = train("L1", 0, Some(1), Some(600), T + 300 * S);
    let bound = observed_bound(l1, a_pos, &between, between.locate(l1).unwrap(), T + 300 * S).unwrap();
    assert_eq!((bound - T) / S, 300);
    assert_eq!((catch(&input(T + 300 * S, Profile::Fastest, 0, "L1", Some(bound))).cutoff - T) / S, 270);
}

#[test]
fn walk_margins_and_lead() {
    assert_eq!(walk_hi_ms(Profile::Fastest, 92_000), 115_000);
    assert_eq!(walk_hi_ms(Profile::Shortest, 100_001), 125_002);
    assert_eq!(walk_hi_ms(Profile::StepFree, 100_000), 150_000);
    assert_eq!(walk_hi_ms(Profile::Assisted, 1), 2);
    let mut i = input(T, Profile::Assisted, 115 * S, "L2", None);
    assert_eq!(rel(catch(&i)).1, 345);
    i.assistance_lead_ms = 60 * S;
    i.clock_uncertainty_ms = 5 * S;
    assert_eq!(rel(catch(&i)), (175, 340, 165, true));
    i.closed = true;
    assert!(!catch(&i).catchable);
    // A departure printed at 32,581 s reads as its minute, 32,580 s.
    let net = network();
    assert_eq!(scheduled_departure_ms(&net, 32_581), scheduled_departure_ms(&net, 32_580));
}

/// Offers between Demo A and Demo B without calibration, with a fixed platform walk.
fn offer_query<'a>(
    networks: &'a [Arc<Network>],
    live: Option<&'a LiveDoc>,
    now: UnixMs,
    profile: Profile,
    walk_ms: i64,
    stations: &'a [StationRef; 2],
    locked_out: &'a [ServiceKey],
) -> OfferQuery<'a> {
    let fence = Fence { package_generation: 1, overlay_revision: 0 };
    let side = |station| StationSide { station, face: None, costs: None, fence, outage: false, platform_walk: PlatformWalk::Ms(walk_ms) };
    OfferQuery {
        clock: EngineClock::exact(now),
        profile,
        assistance_lead_ms: 0,
        railway: &RAILWAY,
        direction: &EASTBOUND,
        a: side(&stations[0]),
        b: side(&stations[1]),
        networks,
        live,
        locked_out,
        active_walk: None,
        facility: &[],
        refused: &[],
    }
}

fn stations() -> [StationRef; 2] {
    [StationRef::new(demo::STATION_A).unwrap(), StationRef::new(demo::STATION_B).unwrap()]
}

fn numbers(list: &[knz_transit::offers::Offer]) -> Vec<&str> {
    list.iter().map(|o| o.key.train_number.as_str()).collect()
}

fn run(networks: &[Arc<Network>], live: Option<&LiveDoc>, now: UnixMs, profile: Profile, walk_ms: i64, locked_out: &[ServiceKey]) -> Offers {
    let st = stations();
    offers(&offer_query(networks, live, now, profile, walk_ms, &st, locked_out)).unwrap()
}

#[test]
fn express_is_not_offered() {
    let nets = [network()];
    let doc = demo_live_doc(demo::CLOCK_START_UNIX_MS);
    assert!(doc.trains.iter().any(|t| t.train_number.as_str() == "X1"), "X1 is running and drawn");
    for now in [demo::CLOCK_START_UNIX_MS - 120 * S, demo::CLOCK_START_UNIX_MS, T] {
        let out = run(&nets, Some(&doc), now, Profile::Fastest, 10 * S, &[]);
        assert_eq!(out.status, OfferStatus::Ok);
        assert!(!numbers(&out.offers).contains(&"X1") && !numbers(&out.too_tight).contains(&"X1"));
        assert_eq!(numbers(&out.offers), ["L1", "L2", "L3"]);
    }
}

#[test]
fn offers_follow_the_catch_vectors() {
    let nets = [network()];
    // At T with a 92 s walk (115 s high): L1 first, slack 35.
    let out = run(&nets, None, T, Profile::Fastest, 92 * S, &[]);
    assert_eq!(numbers(&out.offers), ["L1", "L2", "L3"]);
    assert_eq!(out.offers[0].catch.slack_ms, 35 * S);
    assert_eq!(out.offers[0].live, LiveStatus::TimetableFallback);
    // At T+120 with 64 s left (80 s high): L1 is too tight, L2 leads with slack 190.
    let out = run(&nets, None, T + 120 * S, Profile::Fastest, 64 * S, &[]);
    assert_eq!((numbers(&out.offers), numbers(&out.too_tight)), (vec!["L2", "L3"], vec!["L1"]));
    assert_eq!((out.offers[0].catch.slack_ms, out.too_tight[0].catch.slack_ms), (190 * S, -50 * S));
    // Order by estimated arrival at B plus alighting and the walk.
    assert_eq!(out.offers[0].finish, T + 660 * S + 15 * S + 64 * S);
}

#[test]
fn delay_never_helps() {
    let nets = [network()];
    let now = T + 100 * S;
    let cutoff = |trains: Vec<LiveTrain>| {
        let doc = live(trains);
        let out = run(&nets, Some(&doc), now, Profile::Fastest, 30 * S, &[]);
        let l1 = out.offers.iter().chain(&out.too_tight).find(|o| o.key.train_number.as_str() == "L1").unwrap();
        (l1.catch.cutoff, l1.estimated_departure_a, l1.live)
    };
    let timetable = cutoff(Vec::new()).0;
    assert_eq!(timetable, T + 150 * S);
    for delay in [None, Some(0), Some(60), Some(600), Some(3600), Some(-60)] {
        // Seen between Prev and A: `next` is A, so the bound is the sighting itself.
        let (c, estimate, status) = cutoff(vec![train("L1", 0, Some(1), delay, now - 20 * S)]);
        assert_eq!((c, status), (timetable, LiveStatus::LiveMatched), "delay {delay:?}");
        assert_eq!(estimate, T + 180 * S + i64::from(delay.unwrap_or(0)) * S, "the display adds the delay once");
        // An old sighting raises nothing, whatever the delay.
        let (c, _, status) = cutoff(vec![train("L1", 0, None, delay, now - 91 * S)]);
        assert_eq!((c, status), (timetable, LiveStatus::LiveAging));
    }
    // Only a fresh sighting far away can raise the cutoff.
    let (c, _, _) = cutoff(vec![train("L1", 0, None, Some(600), now - 10 * S)]);
    assert_eq!(c, now - 10 * S + 169 * S - 30 * S);
}

#[test]
fn between_stations_bound_starts_at_next_stop() {
    let net = network();
    let l1 = service(&net, "L1");
    let (a_pos, now) = (l1.stop_pos(1).unwrap(), T + 300 * S);
    let bound = |t: LiveTrain| observed_bound(l1, a_pos, &t, t.locate(l1).unwrap(), now);
    assert_eq!(bound(train("L1", 0, None, Some(600), now)), Some(now + 169 * S));
    assert_eq!(bound(train("L1", 0, Some(1), Some(600), now)), Some(now));
    assert_eq!(bound(train("L1", 1, None, Some(600), now)), Some(now));
    // Older than 90 s: no bound.
    assert_eq!(bound(train("L1", 0, None, Some(600), now - 91 * S)), None);
    assert_eq!(bound(train("L1", 0, None, Some(600), now - 90 * S)), Some(now - 90 * S + 169 * S));
    // Past A: no bound, and the offer is gone.
    assert_eq!(bound(train("L1", 1, Some(2), Some(600), now)), None);
    let doc = live(vec![train("L1", 1, Some(2), Some(600), now)]);
    let out = run(std::slice::from_ref(&net), Some(&doc), now, Profile::Fastest, 10 * S, &[]);
    assert!(!numbers(&out.offers).contains(&"L1") && !numbers(&out.too_tight).contains(&"L1"));
}

#[test]
fn missed_service_stays_out() {
    let nets = [network()];
    let l1 = nets[0].key(service(&nets[0], "L1"));
    let out = run(&nets, None, T - 60 * S, Profile::Fastest, 60 * S, std::slice::from_ref(&l1));
    assert_eq!(numbers(&out.offers), ["L2", "L3"]);
    // The lock-out holds while L1 is still catchable on the timetable, also with live data.
    let doc = demo_live_doc(T - 60 * S);
    let out = run(&nets, Some(&doc), T - 60 * S, Profile::Fastest, 60 * S, std::slice::from_ref(&l1));
    assert_eq!(numbers(&out.offers), ["L2", "L3"]);
    assert!(numbers(&out.too_tight).is_empty());
}

fn other_railway() -> Arc<Network> {
    let mut doc: NetworkDoc = demo_network_doc();
    doc.railway = RailwayId::new("odpt.Railway:Synthetic.Cross").unwrap();
    Arc::new(Network::new(doc, DataMode::Demo).unwrap())
}

#[test]
fn same_number_on_two_railways_are_two_trains() {
    let (demo_line, cross) = (network(), other_railway());
    let both = [demo_line.clone(), cross.clone()];
    let l1 = train("L1", 0, Some(1), Some(60), T);
    // The same number and direction on another railway is not a second candidate.
    let TrainMatch::One(found) = match_train(&both, demo_line.railway(), &l1, T) else { panic!("L1 on the demo line matches once") };
    assert_eq!(found.network.railway(), demo_line.railway());
    let TrainMatch::One(found) = match_train(&both, cross.railway(), &l1, T) else { panic!("L1 on the cross line matches once") };
    assert_eq!(found.network.railway(), cross.railway());
    let (demo_key, cross_key) = (demo_line.key(service(&demo_line, "L1")), cross.key(service(&cross, "L1")));
    assert_ne!(demo_key, cross_key);
    assert_eq!(demo_key.train_number, cross_key.train_number);

    // Missing L1 on the cross line leaves L1 on the demo line offered.
    let out = run(&both, None, T - 60 * S, Profile::Fastest, 60 * S, std::slice::from_ref(&cross_key));
    assert_eq!(numbers(&out.offers), ["L1", "L2", "L3"]);
    assert!(out.offers.iter().all(|o| o.key.railway == *demo_line.railway()));

    // Two services with the same number and direction on one railway: no match, drawn only.
    let mut doc = demo_network_doc();
    let twin = doc.services.iter().find(|s| s.train_number.as_str() == "L2").unwrap().clone();
    doc.services.push(knz_transit::network::Service { train_number: TrainNumber::new("L1").unwrap(), ..twin });
    let twins = [Arc::new(Network::new(doc, DataMode::Demo).unwrap())];
    assert!(matches!(match_train(&twins, demo_line.railway(), &l1, T), TrainMatch::Ambiguous));
    let status = LiveStatus::of(&l1, UpstreamStatus::Ok, false, T);
    assert_eq!(status, LiveStatus::LiveUnscheduled);
}

#[test]
fn aging_steps() {
    let observed = T;
    let t = train("L1", 0, Some(1), Some(60), observed);
    let at = |age_s: i64| LiveStatus::of(&t, UpstreamStatus::Ok, true, observed + age_s * S);
    assert_eq!(at(0), LiveStatus::LiveMatched);
    assert_eq!(at(60), LiveStatus::LiveMatched);
    assert_eq!(at(61), LiveStatus::LiveAging);
    assert_eq!(at(150), LiveStatus::LiveAging);
    assert_eq!(at(151), LiveStatus::TimetableFallback);
    assert_eq!(LiveStatus::of(&t, UpstreamStatus::Down, true, observed), LiveStatus::TimetableFallback);
    assert_eq!(LiveStatus::of(&t, UpstreamStatus::Degraded, true, observed), LiveStatus::LiveMatched);
    assert_eq!(LiveStatus::of(&t, UpstreamStatus::Ok, false, observed + 60 * S), LiveStatus::LiveUnscheduled);
    assert_eq!(LiveStatus::of(&t, UpstreamStatus::Ok, false, observed + 151 * S), LiveStatus::TimetableFallback);
    let mut expired = t.clone();
    expired.valid_until_unix_ms = observed + 30 * S;
    assert_eq!(LiveStatus::of(&expired, UpstreamStatus::Ok, true, observed + 31 * S), LiveStatus::TimetableFallback);

    // In offers: the status follows the age, and a stale train shows no delay.
    let nets = [network()];
    for (age_s, status, delay) in [
        (60, LiveStatus::LiveMatched, Some(60)),
        (61, LiveStatus::LiveAging, Some(60)),
        (150, LiveStatus::LiveAging, Some(60)),
        (151, LiveStatus::TimetableFallback, None),
    ] {
        let doc = live(vec![train("L1", 0, Some(1), Some(60), T - 100 * S)]);
        let out = run(&nets, Some(&doc), T - 100 * S + age_s * S, Profile::Fastest, 10 * S, &[]);
        let l1 = &out.offers[0];
        assert_eq!((l1.key.train_number.as_str(), l1.live, l1.delay_s), ("L1", status, delay), "age {age_s}");
    }
    // No network document: no offer at all.
    let out = run(&[], None, T, Profile::Fastest, 10 * S, &[]);
    assert_eq!((out.status, out.offers.len()), (OfferStatus::Unavailable, 0));
    let expired = run(&nets, None, nets[0].doc().valid_until_unix_ms, Profile::Fastest, 10 * S, &[]);
    assert_eq!(expired.status, OfferStatus::Unavailable);
    // Tomorrow's timetable offers nothing before its service day begins.
    let mut tomorrow = demo_network_doc();
    tomorrow.service_date = knz_transit::ids::ServiceDate::new(2030, 1, 2).unwrap();
    tomorrow.service_day_start_unix_ms += 86_400 * S;
    tomorrow.valid_until_unix_ms += 86_400 * S;
    let tomorrow = [Arc::new(Network::new(tomorrow, DataMode::Demo).unwrap())];
    assert_eq!(run(&tomorrow, None, T + 900 * S, Profile::Fastest, 10 * S, &[]).status, OfferStatus::Unavailable);
    let late = run(&[nets[0].clone(), tomorrow[0].clone()], None, T + 900 * S, Profile::Fastest, 10 * S, &[]);
    assert!(late.offers.is_empty() && late.too_tight.is_empty(), "no later train today, and tomorrow's are not offered");
}

#[test]
fn notices_end_services() {
    let nets = [network()];
    let mut doc = live(Vec::new());
    doc.notices.push(Notice {
        kind: NoticeKind::Cancelled,
        train_number: Some(TrainNumber::new("L2").unwrap()),
        text: knz_transit::doc::Name { ja: "運休".into(), en: None },
    });
    let out = run(&nets, Some(&doc), T - 60 * S, Profile::Fastest, 10 * S, &[]);
    assert_eq!(numbers(&out.offers), ["L1", "L3"]);
    doc.notices.push(Notice { kind: NoticeKind::Suspended, train_number: None, text: knz_transit::doc::Name { ja: "運転見合わせ".into(), en: None } });
    let out = run(&nets, Some(&doc), T - 60 * S, Profile::Fastest, 10 * S, &[]);
    assert_eq!((out.status, out.offers.len()), (OfferStatus::Suspended, 0));
}

#[test]
fn clock_correction() {
    let now = T;
    let sample = ClockSample { offset_ms: 92 * S, uncertainty_ms: 700, sampled_at_device_ms: now - 10 * S };
    assert_eq!(EngineClock::correct(now, Some(sample)), EngineClock { now: now + 92 * S, uncertainty_ms: 700, check_station_clock: false });
    let old = ClockSample { sampled_at_device_ms: now - 3_600_001, ..sample };
    assert_eq!(EngineClock::correct(now, Some(old)), EngineClock { now: now + 92 * S, uncertainty_ms: UNSAMPLED_UNCERTAINTY_MS, check_station_clock: true });
    assert_eq!(EngineClock::correct(now, None), EngineClock { now, uncertainty_ms: 120 * S, check_station_clock: true });

    // A device 90 s slow, corrected by its offset, gets the offers of a correct clock.
    let nets = [network()];
    let st = stations();
    let mut q = offer_query(&nets, None, T, Profile::Fastest, 92 * S, &st, &[]);
    let right = offers(&q).unwrap();
    q.clock = EngineClock::correct(T - 90 * S, Some(ClockSample { offset_ms: 90 * S, uncertainty_ms: 0, sampled_at_device_ms: T - 100 * S }));
    assert_eq!(offers(&q).unwrap(), right);
    // Uncertainty comes off the cutoff.
    q.clock = EngineClock::correct(T, None);
    let unsure = offers(&q).unwrap();
    assert!(unsure.check_station_clock);
    assert_eq!(numbers(&unsure.too_tight), ["L1"]);
    assert_eq!(unsure.offers[0].catch.cutoff, right.offers[1].catch.cutoff - 120 * S);
}

/// Both ends of a trip with real faces and priced access points.
struct Priced {
    faces: [ValidFace; 2],
    costs: [SideCosts; 2],
    stations: [StationRef; 2],
}

impl Priced {
    /// Every access point `seconds` away from the entrance, or unreachable.
    fn new(edit: fn(&mut Value), seconds: [Option<f64>; 2]) -> Self {
        Self::by_car(edit, seconds.map(|s| [s; 6]))
    }

    /// Seconds per car `k` of the 6-car formation (cars 6 to 1).
    fn by_car(edit: fn(&mut Value), seconds: [[Option<f64>; 6]; 2]) -> Self {
        let faces = [common::face(common::A, edit), common::face(common::B, edit)];
        let costs = [0, 1].map(|i| {
            let mut by_access = seconds[i];
            by_access.reverse();
            SideCosts::new(&faces[i], &common::table(&faces[i], &by_access), common::FENCE).unwrap()
        });
        Self { faces, costs, stations: stations() }
    }

    fn query<'a>(&'a self, networks: &'a [Arc<Network>], live: Option<&'a LiveDoc>, now: UnixMs, profile: Profile) -> OfferQuery<'a> {
        let mut q = offer_query(networks, live, now, profile, 0, &self.stations, &[]);
        for (i, side) in [&mut q.a, &mut q.b].into_iter().enumerate() {
            (side.face, side.costs, side.fence) = (Some(&self.faces[i]), Some(&self.costs[i]), common::FENCE);
            side.platform_walk = PlatformWalk::NotPriced;
        }
        q
    }
}

fn no_stop_position(doc: &mut Value) {
    doc["faces"][0]["formations"][0]["nose_s_mm"] = Value::Null;
}

/// Invariant 2: with every lift at B out, no calibration gap turns into an offer.
#[test]
fn step_free_never_offers_an_unreachable_goal() {
    let nets = [network()];
    let mut ten_cars = demo_network_doc();
    ten_cars.services.iter_mut().for_each(|s| s.cars = Some(10));
    let ten_cars = [Arc::new(Network::new(ten_cars, DataMode::Demo).unwrap())];
    type Strip = for<'q> fn(&mut OfferQuery<'q>);
    let keep: Strip = |_| {};
    let no_faces: Strip = |q| (q.a.face, q.b.face) = (None, None);
    let calibrated: fn(&mut Value) = |_| {};
    for (what, edit, networks, strip) in [
        ("calibrated", calibrated, &nets, keep),
        ("no stop position", no_stop_position, &nets, keep),
        ("no face", calibrated, &nets, no_faces),
        ("no formation of that length", calibrated, &ten_cars, keep),
    ] {
        for profile in [Profile::StepFree, Profile::Assisted] {
            let cut = Priced::new(edit, [Some(20.0), None]);
            let mut q = cut.query(networks, None, T, profile);
            strip(&mut q);
            let out = offers(&q).unwrap();
            assert!(out.offers.is_empty() && out.too_tight.is_empty(), "{what}");
            assert_eq!(out.step_free_blocked, Some(NoCarReason::NoStepFreeExit), "{what}");
            // A walk the host still holds from before the outage does not bring the offer back.
            q.b.platform_walk = PlatformWalk::Ms(30 * S);
            assert!(offers(&q).unwrap().offers.is_empty(), "{what}");

            // With the lifts back, the real walk counts.
            let open = Priced::new(edit, [Some(20.0), Some(200.0)]);
            let mut q = open.query(networks, None, T, profile);
            strip(&mut q);
            let out = offers(&q).unwrap();
            assert_eq!((numbers(&out.offers), out.step_free_blocked), (vec!["L1", "L2", "L3"], None), "{what}");
            assert_eq!(out.offers[0].finish, T + 420 * S + 15 * S + 200 * S, "{what}");
            // Priced before an outage: refused, also where no car is chosen from the table.
            q.b.fence.overlay_revision += 1;
            assert_eq!(offers(&q).unwrap_err(), CostError::StaleFence { table: common::FENCE, current: q.b.fence }, "{what}");
        }
        // Without a route, no other profile gets a walk of zero seconds either.
        let cut = Priced::new(edit, [Some(20.0), None]);
        let mut q = cut.query(networks, None, T, Profile::Fastest);
        strip(&mut q);
        assert!(offers(&q).unwrap().offers.is_empty(), "{what}");
    }
}

/// §8.3: no indoor package at B still offers the ride. A loaded one without a walk does not.
#[test]
fn missing_package_at_b_is_not_a_cut_exit() {
    let (nets, st) = ([network()], stations());
    let run = |profile, b| {
        let mut q = offer_query(&nets, None, T, profile, 20 * S, &st, &[]);
        q.b.platform_walk = b;
        offers(&q).unwrap()
    };
    for profile in [Profile::StepFree, Profile::Fastest] {
        let out = run(profile, PlatformWalk::NoIndoorMap);
        assert_eq!((numbers(&out.offers), out.step_free_blocked), (vec!["L1", "L2", "L3"], None));
        assert_eq!(out.offers[0].finish, T + 420 * S + 15 * S);
        assert!(run(profile, PlatformWalk::NoRoute).offers.is_empty());
        let out = run(profile, PlatformWalk::NotPriced);
        assert_eq!((out.offers.len(), out.step_free_blocked), (0, None));
    }
    assert_eq!(run(Profile::StepFree, PlatformWalk::NoRoute).step_free_blocked, Some(NoCarReason::NoStepFreeExit));
    let mut q = offer_query(&nets, None, T, Profile::StepFree, 20 * S, &st, &[]);
    q.a.platform_walk = PlatformWalk::NoRoute;
    assert_eq!(offers(&q).unwrap().step_free_blocked, Some(NoCarReason::NoStepFreeEntry));
}

/// A sighting that no longer counts does not say how long the train is.
#[test]
fn expired_sighting_does_not_set_the_length() {
    let eight = |doc: &mut Value| {
        let formations = doc["faces"][0]["formations"].as_array_mut().unwrap();
        let mut eight = formations[0].clone();
        eight["formation_id"] = json!("synthetic-8");
        eight["cars"] = json!(8);
        eight["car_pitch_mm"] = json!(18_000);
        eight["numbers_front_to_back"] = json!([8, 7, 6, 5, 4, 3, 2, 1]);
        formations.push(eight);
    };
    let trip = Priced::new(eight, [Some(20.0), Some(20.0)]);
    let nets = [network()];
    let mut stated = demo_network_doc();
    stated.services.iter_mut().for_each(|s| s.cars = Some(8));
    let stated = [Arc::new(Network::new(stated, DataMode::Demo).unwrap())];
    let l1 = |networks: &[Arc<Network>], age_s: i64, edit: fn(&mut LiveDoc)| {
        let mut doc = live(vec![LiveTrain { cars: Some(6), ..train("L1", 0, Some(1), Some(0), T - age_s * S) }]);
        edit(&mut doc);
        let out = offers(&trip.query(networks, Some(&doc), T, Profile::Fastest)).unwrap();
        let offer = out.offers.into_iter().find(|o| o.key.train_number.as_str() == "L1").unwrap();
        let length = match offer.car.advice {
            CarAdvice::One(pick) => Some(pick.formation_id.as_str().to_owned()),
            CarAdvice::ByFormation(picks) if picks.len() == 2 => None,
            other => panic!("{other:?}"),
        };
        (offer.live, length)
    };
    let (six, eight) = (Some("synthetic-6".to_owned()), Some("synthetic-8".to_owned()));
    let down: fn(&mut LiveDoc) = |doc| doc.upstream = UpstreamStatus::Down;
    let expired: fn(&mut LiveDoc) = |doc| doc.trains[0].valid_until_unix_ms = T - 1;
    assert_eq!(l1(&nets, 10, |_| {}), (LiveStatus::LiveMatched, six.clone()));
    assert_eq!(l1(&nets, 100, |_| {}), (LiveStatus::LiveAging, six.clone()));
    assert_eq!(l1(&stated, 10, |_| {}), (LiveStatus::LiveMatched, six));
    for (age_s, edit) in [(151, (|_| {}) as fn(&mut LiveDoc)), (10, down), (10, expired)] {
        assert_eq!(l1(&nets, age_s, edit), (LiveStatus::TimetableFallback, None), "length unknown again");
        assert_eq!(l1(&stated, age_s, edit), (LiveStatus::TimetableFallback, eight.clone()), "the timetable's length");
    }
}

/// Invariant 3: a sighting from the future proves nothing and never raises the cutoff.
#[test]
fn future_sighting_is_not_fresh() {
    let nets = [network()];
    let l1 = service(&nets[0], "L1");
    let now = T + 100 * S;
    for (ahead_ms, status) in [
        (0, LiveStatus::LiveMatched),
        (1, LiveStatus::LiveAging),
        (30 * S, LiveStatus::LiveAging),
        (30 * S + 1, LiveStatus::TimetableFallback),
        (3_600 * S, LiveStatus::TimetableFallback),
    ] {
        let t = train("L1", 0, None, Some(600), now + ahead_ms);
        assert_eq!(LiveStatus::of(&t, UpstreamStatus::Ok, true, now), status, "{ahead_ms} ms ahead");
        let bound = observed_bound(l1, 1, &t, t.locate(l1).unwrap(), now);
        assert_eq!(bound.is_some(), ahead_ms == 0, "{ahead_ms} ms ahead");
        let out = run(&nets, Some(&live(vec![t])), now, Profile::Fastest, 10 * S, &[]);
        let offer = out.offers.iter().find(|o| o.key.train_number.as_str() == "L1").unwrap();
        let cutoff = if ahead_ms == 0 { now + 169 * S - 30 * S } else { T + 150 * S };
        assert_eq!((offer.live, offer.catch.cutoff), (status, cutoff), "{ahead_ms} ms ahead");
    }
    // Within clock skew, "already left A" still takes the train off the list.
    let left = live(vec![train("L1", 1, Some(2), Some(0), now + S)]);
    assert_eq!(numbers(&run(&nets, Some(&left), now, Profile::Fastest, 10 * S, &[]).offers), ["L2", "L3"]);
    // Extreme stamps do not overflow.
    for at in [i64::MIN, i64::MAX] {
        let t = LiveTrain { valid_until_unix_ms: i64::MAX, observed_at_unix_ms: at, ..train("L1", 0, None, None, now) };
        assert_eq!(LiveStatus::of(&t, UpstreamStatus::Ok, true, now), LiveStatus::TimetableFallback);
        assert_eq!(observed_bound(l1, 1, &t, t.locate(l1).unwrap(), now), None);
    }
}

/// Only a real departure and a real arrival make a running time. A dwell is not one.
#[test]
fn missing_stop_times_credit_no_running_time() {
    // Prev → A → B; the train is near A and the traveller boards at B. A to B runs 240 s, after 1,000 s at A.
    let now = T + 1_000 * S;
    let bound = |a: (Option<i32>, Option<i32>), b: (Option<i32>, Option<i32>)| {
        let mut doc = demo_network_doc();
        let l1 = doc.services.iter_mut().find(|s| s.train_number.as_str() == "L1").unwrap();
        for (stop, (arrival, departure)) in l1.stops[1..3].iter_mut().zip([a, b]) {
            (stop.arrival_s, stop.departure_s) = (arrival.map(|s| demo::T_S + s), departure.map(|s| demo::T_S + s));
        }
        l1.stops[3].arrival_s = Some(demo::T_S + 5_000);
        let net = Network::new(doc, DataMode::Demo).unwrap();
        let (l1, t) = (service(&net, "L1"), train("L1", 1, None, None, now));
        observed_bound(l1, 2, &t, t.locate(l1).unwrap(), now).map(|b| (b - now) / S)
    };
    assert_eq!(bound((Some(150), Some(1_150)), (Some(1_390), Some(2_390))), Some(144), "0.85 × 240 − 60");
    assert_eq!(bound((Some(150), None), (Some(1_390), Some(2_390))), Some(0), "no departure: its arrival would add the dwell at A");
    assert_eq!(bound((Some(150), Some(1_150)), (None, Some(2_390))), Some(0), "no arrival: its departure would add the dwell at B");
    assert_eq!(bound((Some(150), None), (None, Some(2_390))), Some(0));
    assert_eq!(bound((Some(150), Some(1_390)), (Some(1_390), Some(2_390))), Some(0), "no time between them");
}

/// §11: after midnight, missing the last train does not roll on to the next morning.
#[test]
fn missed_last_train_does_not_roll_on() {
    const DAY_MS: i64 = 86_400 * S;
    // The last train leaves A at 24:03 of 1 January.
    let mut first_day = demo_network_doc();
    let to_midnight = 86_400 - demo::T_S;
    let mut last = first_day.services.iter().find(|s| s.train_number.as_str() == "L1").unwrap().clone();
    last.train_number = TrainNumber::new("LAST").unwrap();
    for stop in &mut last.stops {
        stop.arrival_s = stop.arrival_s.map(|s| s + to_midnight);
        stop.departure_s = stop.departure_s.map(|s| s + to_midnight);
    }
    first_day.services.push(last);
    let mut second_day = demo_network_doc();
    second_day.service_date = knz_transit::ids::ServiceDate::new(2030, 1, 2).unwrap();
    second_day.service_day_start_unix_ms += DAY_MS;
    second_day.valid_until_unix_ms += DAY_MS;
    let [first_day, second_day] = [first_day, second_day].map(|doc| Arc::new(Network::new(doc, DataMode::Demo).unwrap()));
    let midnight = second_day.doc().service_day_start_unix_ms;
    let rollover = first_day.doc().valid_until_unix_ms;
    assert!(midnight < rollover, "the two service days overlap");
    for nets in [[first_day.clone(), second_day.clone()], [second_day, first_day]] {
        let at = |now| run(&nets, None, now, Profile::Fastest, 10 * S, &[]);
        assert_eq!(numbers(&at(midnight - 60 * S).offers), ["LAST"]);
        assert_eq!(numbers(&at(midnight + 60 * S).offers), ["LAST"], "00:01: only the last train of the running service day");
        let too_late = at(midnight + 170 * S);
        assert_eq!((numbers(&too_late.offers), numbers(&too_late.too_tight)), (vec![], vec!["LAST"]));
        for now in [midnight + 300 * S, rollover - 1] {
            let missed = at(now);
            assert_eq!((missed.status, missed.offers.len(), missed.too_tight.len()), (OfferStatus::Ok, 0, 0));
        }
        // From the rollover on, the next day runs.
        assert_eq!(numbers(&at(rollover).offers), ["L1", "L2", "L3"]);
    }
}

#[test]
fn line_wide_cancellation_offers_nothing() {
    let nets = [network()];
    let notice = |kind, train_number| Notice { kind, train_number, text: knz_transit::doc::Name { ja: "運休".into(), en: None } };
    let with = |n: Notice| {
        let mut doc = demo_live_doc(T - 60 * S);
        doc.notices.push(n);
        let out = run(&nets, Some(&doc), T - 60 * S, Profile::Fastest, 10 * S, &[]);
        (out.status, out.offers.len(), out.too_tight.len())
    };
    assert_eq!(with(notice(NoticeKind::Cancelled, None)), (OfferStatus::Suspended, 0, 0));
    assert_eq!(with(notice(NoticeKind::Suspended, None)), (OfferStatus::Suspended, 0, 0));
    assert_eq!(with(notice(NoticeKind::Info, None)), (OfferStatus::Ok, 3, 0));
    assert_eq!(with(notice(NoticeKind::Cancelled, TrainNumber::new("L1").ok())), (OfferStatus::Ok, 2, 0));
}

/// §5.3: both platforms can be reached, but no single car can be reached at A
/// and left at B. Two separate walks are not a trip.
#[test]
fn no_shared_car_is_no_offer() {
    let nets = [network()];
    let only = |k: usize| {
        let mut seconds = [None; 6];
        seconds[k] = Some(20.0);
        seconds
    };
    let calibrated: fn(&mut Value) = |_| {};
    let split = Priced::by_car(calibrated, [only(4), only(0)]);
    for (profile, blocked) in [
        (Profile::StepFree, Some(NoCarReason::NoStepFreeExit)),
        (Profile::Assisted, Some(NoCarReason::NoStepFreeExit)),
        (Profile::Fastest, None),
        (Profile::Shortest, None),
    ] {
        let out = offers(&split.query(&nets, None, T, profile)).unwrap();
        assert_eq!((out.offers.len(), out.too_tight.len(), out.step_free_blocked), (0, 0, blocked), "{profile:?}");
        // The same car at both ends is a trip.
        let shared = Priced::by_car(calibrated, [only(4), only(4)]);
        assert_eq!(numbers(&offers(&shared.query(&nets, None, T, profile)).unwrap().offers), ["L1", "L2", "L3"], "{profile:?}");
        // Without a stop position nothing says which car stands where, so the platform walks still count.
        let unknown = Priced::by_car(no_stop_position, [only(4), only(0)]);
        let out = offers(&unknown.query(&nets, None, T, profile)).unwrap();
        assert_eq!(numbers(&out.offers), ["L1", "L2", "L3"], "{profile:?}");
        assert_eq!(out.offers[0].car.advice, CarAdvice::None(NoCarReason::Uncalibrated));
    }
    // Another length the train may have, without a stop position, does not bring the offer back.
    let with_unknown_eight: fn(&mut Value) = |doc| {
        let formations = doc["faces"][0]["formations"].as_array_mut().unwrap();
        let mut eight = formations[0].clone();
        eight["formation_id"] = json!("synthetic-8");
        eight["cars"] = json!(8);
        eight["nose_s_mm"] = Value::Null;
        eight["numbers_front_to_back"] = Value::Null;
        formations.push(eight);
    };
    let mixed = Priced::by_car(with_unknown_eight, [only(4), only(0)]);
    let out = offers(&mixed.query(&nets, None, T, Profile::StepFree)).unwrap();
    assert_eq!((out.offers.len(), out.step_free_blocked), (0, Some(NoCarReason::NoStepFreeExit)));
    // A train that turns round between A and B brings k = 5 at A to k = 0 at B.
    let mut turning = demo_network_doc();
    turning
        .stations
        .push(knz_transit::network::NetworkStation { id: StationRef::new("odpt.Station:Synthetic.Demo.Turn").unwrap(), ..turning.stations[3].clone() });
    for s in turning.services.iter_mut().filter(|s| s.train_number.as_str() != "X1") {
        let left_a = s.stops[1].departure_s.unwrap();
        s.stops.insert(2, knz_transit::network::Stop { station: 4, arrival_s: Some(left_a + 60), departure_s: Some(left_a + 90) });
        s.reverses_after = vec![4];
    }
    let turning = [Arc::new(Network::new(turning, DataMode::Demo).unwrap())];
    let offered = |k_a| {
        let trip = Priced::by_car(calibrated, [only(k_a), only(0)]);
        offers(&trip.query(&turning, None, T, Profile::StepFree)).unwrap().offers.len()
    };
    assert_eq!((offered(5), offered(0)), (3, 0));
}

/// What remains of the walk to car 2's door says nothing about car 6.
#[test]
fn remaining_walk_counts_only_for_its_own_door() {
    let nets = [network()];
    // StepFree: L1's cutoff is T+105, ten seconds away.
    let now = T + 95 * S;
    // At A, car 6 (k = 0) is 64 s away and car 2 (k = 4) 20 s by the last table.
    let at_a = [Some(64.0), None, None, None, Some(20.0), None];
    let to_car_2 = ActiveWalk { wait_node: 434, wait_offset_mm: 0, remaining_ms: 5 * S };
    let plan = |at_b: [Option<f64>; 6], active_walk| {
        let trip = Priced::by_car(|_| {}, [at_a, at_b]);
        let mut q = trip.query(&nets, None, now, Profile::StepFree);
        q.active_walk = active_walk;
        let out = offers(&q).unwrap();
        let picks: Vec<_> = out
            .offers
            .iter()
            .map(|o| {
                let pick = o.car.advice.guidance_pick().unwrap();
                (o.key.train_number.to_string(), pick.k, pick.walk_a_ms, o.catch.ready_hi - now)
            })
            .collect();
        (picks, numbers(&out.too_tight).join(" "))
    };
    let pick = |number: &str, k: u8, walk_s: i64| (number.to_owned(), k, walk_s * S, walk_s * S * 3 / 2);

    // Both doors lead out at B, car 2's the long way round: L1 only with car 2, on the 5 s that remain.
    let detour = [Some(150.0), None, None, None, Some(250.0), None];
    assert_eq!(plan(detour, Some(to_car_2)), (vec![pick("L1", 4, 5), pick("L2", 0, 64), pick("L3", 0, 64)], String::new()));
    // ev-b at B is out and car 2 has no exit: car 6 is 64 s away, not 5 s, so L1 is gone.
    let cut = [Some(150.0), None, None, None, None, None];
    assert_eq!(plan(cut, Some(to_car_2)), (vec![pick("L2", 0, 64), pick("L3", 0, 64)], "L1".to_owned()));
    // Another node, or another door from the same node, is another walk: the table's 20 s are too long for L1.
    for other in [None, Some(ActiveWalk { wait_node: 411, ..to_car_2 }), Some(ActiveWalk { wait_offset_mm: 1, ..to_car_2 })] {
        assert_eq!(plan(detour, other), (vec![pick("L2", 0, 64), pick("L3", 0, 64)], "L1".to_owned()), "{other:?}");
    }
    // More left than the table says: what remains counts.
    let slow = ActiveWalk { remaining_ms: 40 * S, ..to_car_2 };
    let only_car_2 = [None, None, None, None, Some(100.0), None];
    assert_eq!(plan(only_car_2, Some(slow)), (vec![pick("L2", 4, 40), pick("L3", 4, 40)], "L1".to_owned()));
}
