//! Catch math, clock, data age and offers (SPEC §4.4, §6).
use std::sync::{Arc, LazyLock};

use knz_core::{Fence, Profile};
use knz_transit::catch::{catch, observed_bound, scheduled_departure_ms, walk_hi_ms, CatchInput, ClockSample, EngineClock, UNSAMPLED_UNCERTAINTY_MS};
use knz_transit::ids::{RailDirection, RailwayId, ServiceKey, StationRef, TrainNumber, UnixMs};
use knz_transit::live::{match_train, LiveDoc, LiveStatus, LiveTrain, Notice, NoticeKind, TrainMatch, UpstreamStatus};
use knz_transit::network::{Network, NetworkDoc};
use knz_transit::offers::{offers, OfferQuery, OfferStatus, Offers, StationSide};
use knz_transit::provider::{demo, demo_live_doc, demo_network_doc};
use knz_transit::DataMode;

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
    let side = |station| StationSide { station, face: None, costs: None, fence, outage: false, platform_walk_ms: Some(walk_ms) };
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
        remaining_walk_a_ms: None,
        facility: &[],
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
