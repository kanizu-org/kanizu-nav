//! Landmark-first banners: the per-level POI index, at/after geometry, the
//! phrase table and its caps, escalator banks, standing side, and elevator
//! exits. All inputs are synthetic.

use std::sync::Arc;

use knz_core::guidance::{GuidedRoute, Labels, Maneuver};
use knz_core::package::manifest::{EscalatorStandSide, Locale};
use knz_core::package::{LoadedPackage, OpenOptions};
use knz_core::routing::{Profile, RouteOutcome, RouteRequest};
use knz_core::session::NavSession;
use knz_core::testkit::{demo_station, random_station, rfc3339, DemoOptions, Fixture, GraphAuthor, LEVEL_1F, LEVEL_2F, NOW_MS};
use knz_nav::landmarks::{escalator_banks, select};
use knz_nav::phrases::{width, BANNER_CAP};
use knz_nav::{Banner, EscalatorBank, LandmarkIndex, NavMode, NavState, Relation, RideStage, Trip, TripOptions, TripPhase};
use serde_json::{json, Value};

fn open(fixture: &Fixture) -> Arc<LoadedPackage> {
    Arc::new(LoadedPackage::from_bytes(fixture.build().into(), &OpenOptions::default()).expect("fixture opens"))
}

fn station(g: &GraphAuthor, pois: Vec<Value>) -> Fixture {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": pois });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    fixture
}

fn guide(pkg: &Arc<LoadedPackage>, from: u32, to: u32, profile: Profile) -> GuidedRoute {
    let mut session = NavSession::new(pkg.clone());
    let overlay = json!({ "station_id": "demo-central", "generated_at": rfc3339(NOW_MS - 60_000), "valid_until": rfc3339(NOW_MS + 900_000), "outages": [] });
    session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap();
    let graph = pkg.graph();
    let request = RouteRequest::new(graph.node_index(from).unwrap(), graph.node_index(to).unwrap(), profile);
    match session.route(&request, NOW_MS).unwrap() {
        RouteOutcome::Route(route) => session.guide(&route, &Labels::default()),
        other => panic!("expected a route, got {other:?}"),
    }
}

/// East along y = 0, then a left turn north at (30, 0).
fn corner() -> GraphAuthor {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 30.0, 30.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g
}

fn poi(g: &GraphAuthor, id: &str, ja: &str, en: &str, category: &str, at: (f64, f64)) -> Value {
    g.poi(id, json!({ "ja": ja, "en": en }), category, LEVEL_1F, at, 2)
}

/// The landmark the left turn at the corner names, if any.
fn corner_landmark(pois: Vec<Value>) -> Option<(String, Relation, String, String)> {
    let g = corner();
    let pkg = open(&station(&g, pois));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    let turn = guided.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    let picked = select(&pkg, &LandmarkIndex::build(&pkg), &guided);
    picked[turn].as_ref().map(|lm| (lm.id.clone(), lm.relation, lm.name.ja().to_owned(), lm.name.en().to_owned()))
}

fn start(pkg: &Arc<LoadedPackage>, guided: GuidedRoute, locale: Locale, mode: NavMode) -> Trip {
    Trip::start(pkg, guided, TripOptions { mode, locale, profile: Profile::Fastest, ..TripOptions::default() }, 0)
}

/// Every distinct state of a paced demo walk, start to arrival.
fn demo_walk(pkg: &Arc<LoadedPackage>, guided: &GuidedRoute, locale: Locale) -> Vec<NavState> {
    let mut trip = start(pkg, guided.clone(), locale, NavMode::Demo);
    let mut states = vec![trip.state().clone()];
    for tick in 1..=2_000 {
        let state = trip.tick(pkg, tick * 250).clone();
        let arrived = matches!(state.phase, TripPhase::Arrived);
        if states.last().is_none_or(|s| s.banner != state.banner || s.phase != state.phase) {
            states.push(state);
        }
        if arrived {
            return states;
        }
    }
    panic!("demo walk never arrived");
}

fn assert_banner_rules(banner: &Banner) {
    for text in std::iter::once(&banner.primary).chain(banner.lookahead.as_ref().map(|l| &l.text)) {
        let t = &text.text;
        assert!(width(t) <= BANNER_CAP, "over the cap: {t:?} ({} units)", width(t));
        if text.lang == "ja" {
            assert!(t.chars().count() <= 14 || !t.chars().any(|c| c as u32 >= 0x3000), "ja over 14 characters: {t:?}");
        }
        assert!(!has_metres(t), "metres belong in countdown_m: {t:?}");
    }
}

/// "25 m", "25m" or "25メートル": a distance spelled out in the text.
fn has_metres(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    chars.iter().enumerate().filter(|(_, c)| c.is_ascii_digit()).any(|(i, _)| {
        let rest: String = chars[i + 1..].iter().skip_while(|c| **c == ' ').collect();
        rest.starts_with("メートル") || (rest.starts_with('m') && !rest[1..].starts_with(|c: char| c.is_alphabetic()))
    })
}

#[test]
fn turn_names_a_landmark_at_the_corner() {
    let g = corner();
    let lm = corner_landmark(vec![poi(&g, "poi-info", "案内所", "Info Desk", "information", (31.0, -3.0))]);
    assert_eq!(lm, Some(("poi-info".into(), Relation::At, "案内所".into(), "Info Desk".into())));
}

#[test]
fn turn_names_a_landmark_just_passed_as_after() {
    let g = corner();
    let lm = corner_landmark(vec![poi(&g, "poi-info", "案内所", "Info Desk", "information", (23.0, 3.0))]);
    assert_eq!(lm.map(|l| l.1), Some(Relation::After));
}

#[test]
fn landmarks_past_the_turn_behind_or_off_the_path_are_never_named() {
    let g = corner();
    for at in [(37.0, 0.0), (35.0, 3.5), (15.0, 0.0), (5.0, 1.0), (30.0, -9.0), (22.0, 8.0)] {
        assert_eq!(corner_landmark(vec![poi(&g, "poi-info", "案内所", "Info Desk", "information", at)]), None, "{at:?}");
    }
}

#[test]
fn ilnm_prefers_pre_turn_over_post_turn_landmarks() {
    let g = corner();
    // Equal salience and distance from vertex: pre-turn (`along = -2.0`) must beat post-turn (`along = +2.0`),
    // and pre-turn `After` (`along = -4.5`) must beat post-turn `At` (`along = +3.5`) of equal salience.
    let pre_at = poi(&g, "poi-pre-at", "案内所A", "Info A", "information", (28.0, 2.0));
    let post_at = poi(&g, "poi-post-at", "案内所B", "Info B", "information", (32.0, -2.0));
    assert_eq!(corner_landmark(vec![pre_at, post_at]).unwrap().0, "poi-pre-at", "pre-turn along <= 0 beats post-turn along > 0");

    let pre_after = poi(&g, "poi-pre-after", "案内所C", "Info C", "information", (25.5, 1.0));
    let post_far = poi(&g, "poi-post-far", "案内所D", "Info D", "information", (33.5, -1.0));
    let chosen = corner_landmark(vec![pre_after, post_far]).unwrap();
    assert_eq!((chosen.0.as_str(), chosen.1), ("poi-pre-after", Relation::After));
}

#[test]
fn t_junction_names_prominent_landmark_directly_ahead_as_before() {
    let g = corner();
    let ahead = poi(&g, "poi-info", "案内所", "Info Desk", "information", (35.0, 0.5));
    let lm = corner_landmark(vec![ahead.clone()]).expect("T-junction landmark ahead");
    assert_eq!((lm.0.as_str(), lm.1), ("poi-info", Relation::Before));

    let pkg = open(&station(&g, vec![ahead]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    assert_eq!(start(&pkg, guided.clone(), Locale::En, NavMode::Live).state().banner.primary.text, "Turn left before Info Desk");
    assert_eq!(start(&pkg, guided.clone(), Locale::Ja, NavMode::Live).state().banner.primary.text, "案内所の手前で左へ");
    assert_eq!(start(&pkg, guided.clone(), Locale::ZhHant, NavMode::Live).state().banner.primary.text, "在案内所前左轉");
    assert_eq!(start(&pkg, guided.clone(), Locale::ZhHans, NavMode::Live).state().banner.primary.text, "在案内所前左转");
    assert_eq!(start(&pkg, guided, Locale::Ko, NavMode::Live).state().banner.primary.text, "Info Desk 앞에서 좌회전");
}

#[test]
fn long_straight_continue_leg_picks_mid_leg_confirmation_landmark() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 40.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));

    // Mid-leg (x = 20 = 50% of 40 m, lateral = 2 m <= 6 m): picked!
    let mid = g.poi("poi-mid", json!({ "ja": "売店", "en": "Kiosk" }), "information", LEVEL_1F, (20.0, 2.0), 1);
    // Outside 20%..80% (x = 4 = 10%): ignored.
    let early = g.poi("poi-early", json!({ "ja": "案内所", "en": "Info" }), "information", LEVEL_1F, (4.0, 1.0), 1);
    let pkg = open(&station(&g, vec![mid, early]));
    let guided = guide(&pkg, 1, 2, Profile::Fastest);
    let cont = guided.steps.iter().position(|s| s.maneuver == Maneuver::Continue).expect("continue step");
    let picked = select(&pkg, &LandmarkIndex::build(&pkg), &guided);
    assert_eq!(picked[cont].as_ref().map(|l| l.id.as_str()), Some("poi-mid"));

    // Short leg (< 25 m): no mid-leg confirmation landmark.
    let mut short_g = GraphAuthor::new();
    short_g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    short_g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    short_g.edge(1, 2, json!({}));
    let short_mid = short_g.poi("poi-mid", json!({ "ja": "売店", "en": "Kiosk" }), "information", LEVEL_1F, (10.0, 1.0), 1);
    let short_pkg = open(&station(&short_g, vec![short_mid]));
    let short_guided = guide(&short_pkg, 1, 2, Profile::Fastest);
    let short_cont = short_guided.steps.iter().position(|s| s.maneuver == Maneuver::Continue).expect("continue step");
    assert_eq!(select(&short_pkg, &LandmarkIndex::build(&short_pkg), &short_guided)[short_cont], None);
}

#[test]
fn step_chunking_caps_chunks_at_five_and_splits_on_floor_changes() {
    // Zig-zag corridor with 8 turns (> 5 steps on one floor) to exercise chunk splitting.
    let mut g = GraphAuthor::new();
    let coords = [(0.0, 0.0), (12.0, 0.0), (12.0, 12.0), (24.0, 12.0), (24.0, 0.0), (36.0, 0.0), (36.0, 12.0), (48.0, 12.0), (48.0, 0.0)];
    for (idx, &(x, y)) in coords.iter().enumerate() {
        g.node((idx + 1) as u64, x, y, LEVEL_1F, "walk");
        if idx > 0 {
            g.edge(idx as u64, (idx + 1) as u64, json!({}));
        }
    }
    let pkg = open(&station(&g, Vec::new()));
    let guided = guide(&pkg, 1, coords.len() as u32, Profile::Fastest);
    assert!(guided.steps.len() > knz_nav::MAX_CHUNK_STEPS);
    let chunks = knz_nav::chunk_steps(&guided);
    assert!(chunks.len() >= 2);
    let mut covered = 0usize;
    for chunk in &chunks {
        assert_eq!(chunk.start_step, covered);
        let len = chunk.end_step - chunk.start_step + 1;
        assert!((1..=knz_nav::MAX_CHUNK_STEPS).contains(&len), "chunk size {len} exceeds cap");
        covered = chunk.end_step + 1;
    }
    assert_eq!(covered, guided.steps.len());
}

#[test]
fn generic_names_need_a_sign_code_and_machine_names_lose_to_human_ones() {
    let g = corner();
    let mut shop = g.poi("poi-shop", json!({ "ja": "店舗", "en": "Shop", "_generic": true }), "shop", LEVEL_1F, (31.0, -2.0), 2);
    assert_eq!(corner_landmark(vec![shop.clone()]), None, "a generic \"Shop\" says nothing");
    shop["signage_code"] = json!("S4");
    let named = corner_landmark(vec![shop]).expect("the sign code stands in");
    assert_eq!((named.2.as_str(), named.3.as_str()), ("S4", "S4"));

    let mut atm = poi(&g, "poi-atm", "ATM", "ATM", "atm", (31.0, -2.0));
    atm["name"]["_machine"] = json!(true);
    let lockers = poi(&g, "poi-lockers", "ロッカー", "Lockers", "locker", (31.0, 2.0));
    assert_eq!(corner_landmark(vec![atm, lockers]).unwrap().0, "poi-lockers");
}

#[test]
fn salience_sign_codes_and_frontage_steer_the_choice() {
    let g = corner();
    let restroom = poi(&g, "poi-wc", "トイレ", "Restrooms", "restroom", (31.0, -2.0));
    let mut kiosk = poi(&g, "poi-kiosk", "売店", "Kiosk", "shop", (31.0, 2.0));
    assert_eq!(corner_landmark(vec![restroom.clone(), kiosk.clone()]).unwrap().0, "poi-wc", "restrooms outrank a kiosk by category");
    kiosk["signage_code"] = json!("K2");
    assert_eq!(corner_landmark(vec![restroom.clone(), kiosk.clone()]).unwrap().0, "poi-kiosk", "a sign code is worth reading");
    kiosk["salience"] = json!(0.0);
    assert_eq!(corner_landmark(vec![restroom, kiosk]).unwrap().0, "poi-wc", "authored salience overrides the tier");

    // A deep room whose doorway opens onto the corner.
    let mut room = poi(&g, "poi-room", "待合室", "Waiting Room", "waiting_room", (31.0, -25.0));
    assert_eq!(corner_landmark(vec![room.clone()]), None);
    let (lon, lat) = g.geo.lon_lat(31.0, -2.0);
    room["frontage"] = json!([lon, lat]);
    assert_eq!(corner_landmark(vec![room]).unwrap().0, "poi-room");
}

#[test]
fn two_of_a_kind_at_one_corner_are_ambiguous() {
    let g = corner();
    let left = poi(&g, "poi-wc-a", "トイレ", "Restrooms", "restroom", (31.0, 2.0));
    let right = poi(&g, "poi-wc-b", "トイレ", "Restrooms", "restroom", (31.0, -2.0));
    let gate = poi(&g, "poi-exit", "東口", "East Exit", "exit", (29.0, 4.0));
    assert_eq!(corner_landmark(vec![left, right, gate]).unwrap().0, "poi-exit");
}

#[test]
fn banner_reads_landmark_first_and_pins_its_anchor() {
    let g = corner();
    let pkg = open(&station(&g, vec![poi(&g, "poi-info", "案内所", "Info Desk", "information", (31.0, -3.0))]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    let info = pkg.pois().index_of("poi-info").unwrap();

    let trip = start(&pkg, guided.clone(), Locale::En, NavMode::Live);
    let banner = &trip.state().banner;
    assert_eq!(banner.primary.text, "Turn left at Info Desk");
    assert_eq!(banner.anchors[0].as_deref(), Some("poi-info"));
    assert_eq!(banner.anchor_ja.as_deref(), Some("案内所"), "an English UI also shows the sign's own words");
    assert_eq!(trip.nav_view().anchors[0], info);

    let trip = start(&pkg, guided, Locale::Ja, NavMode::Live);
    assert_eq!(trip.state().banner.primary.text, "案内所で左へ");
    assert_eq!(trip.state().banner.anchor_ja, None, "already in Japanese");

    let pkg = open(&station(&g, vec![poi(&g, "poi-info", "案内所", "Info Desk", "information", (23.0, 3.0))]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    assert_eq!(start(&pkg, guided.clone(), Locale::En, NavMode::Live).state().banner.primary.text, "Turn left after Info Desk");
    assert_eq!(start(&pkg, guided, Locale::Ja, NavMode::Live).state().banner.primary.text, "案内所を過ぎて左へ");
}

#[test]
fn long_names_fall_back_to_the_sign_code_or_shrink_to_the_cap() {
    let g = corner();
    let mut long = poi(&g, "poi-long", "とても長い名前の待合スペース北側", "Extraordinarily Long Waiting Lounge North", "waiting_room", (31.0, -3.0));
    let pkg = open(&station(&g, vec![long.clone()]));
    for locale in [Locale::En, Locale::Ja] {
        let trip = start(&pkg, guide(&pkg, 1, 3, Profile::Fastest), locale, NavMode::Live);
        let text = &trip.state().banner.primary.text;
        assert!(width(text) <= BANNER_CAP, "{text:?}");
        assert!(text.contains('…'), "the name is shortened, not the verb: {text:?}");
        assert_banner_rules(&trip.state().banner);
    }
    long["signage_code"] = json!("W2");
    let pkg = open(&station(&g, vec![long]));
    let trip = start(&pkg, guide(&pkg, 1, 3, Profile::Fastest), Locale::En, NavMode::Live);
    assert_eq!(trip.state().banner.primary.text, "Turn left at W2");
}

#[test]
fn a_turn_close_behind_another_reads_as_then() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 30.0, 8.0, LEVEL_1F, "walk");
    g.node(4, 60.0, 8.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(3, 4, json!({}));
    let pkg = open(&station(&g, Vec::new()));
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    for (locale, primary, then) in [(Locale::En, "Turn left", "Then turn right"), (Locale::Ja, "左に曲がる", "すぐ右へ")] {
        let trip = start(&pkg, guided.clone(), locale, NavMode::Live);
        let banner = &trip.state().banner;
        assert_eq!(banner.primary.text, primary);
        assert!(banner.chained.is_some());
        assert_eq!(banner.lookahead.as_ref().map(|l| l.text.text.as_str()), Some(then));
    }
}

#[test]
fn fare_gate_banner_names_the_gate() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 22.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 40.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-a", "name": { "ja": "中央改札", "en": "Central Gate" } }));
    g.edge(3, 4, json!({ "fare_zone_id": "paid-a" }));
    let pkg = open(&station(&g, Vec::new()));
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    let en: Vec<String> = demo_walk(&pkg, &guided, Locale::En).iter().map(|s| s.banner.primary.text.clone()).collect();
    assert!(en.iter().any(|t| t == "Enter through Central Gate"), "{en:?}");
    let ja: Vec<String> = demo_walk(&pkg, &guided, Locale::Ja).iter().map(|s| s.banner.primary.text.clone()).collect();
    assert!(ja.iter().any(|t| t == "中央改札から入場"), "{ja:?}");
}

/// Three parallel up escalators at x = -2, 0, 2, riding north from y = 0 to 12.
/// The walk starts and ends at `x`, so the router takes the escalator there.
fn bank_station(x: f64, conventions: Option<Value>) -> Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    g.node(1, x, -20.0, LEVEL_1F, "walk");
    g.node(2, x, 30.0, LEVEL_2F, "walk");
    for (k, ex) in [-2.0, 0.0, 2.0].into_iter().enumerate() {
        let (entry, exit) = (10 + k as u64, 20 + k as u64);
        g.node(entry, ex, 0.0, LEVEL_1F, "landing");
        g.node(exit, ex, 12.0, LEVEL_2F, "landing");
        g.edge(1, entry, json!({}));
        g.edge(entry, exit, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": format!("es-{k}") }));
        g.edge(exit, 2, json!({}));
    }
    let mut fixture = station(&g, Vec::new());
    if let Some(c) = conventions {
        fixture.manifest["conventions"] = c;
    }
    open(&fixture)
}

#[test]
fn escalator_bank_says_which_escalator_to_take() {
    for (x, index, en, ja) in [
        (0.0, 1, "Center escalator, up", "中央のエスカレーター（上り）"),
        (-2.0, 0, "Left escalator, up", "左のエスカレーター（上り）"),
        (2.0, 2, "Right escalator, up", "右のエスカレーター（上り）"),
    ] {
        let pkg = bank_station(x, None);
        let guided = guide(&pkg, 1, 2, Profile::Fastest);
        assert_eq!(escalator_banks(&pkg, &guided), [Some(EscalatorBank { index, count: 3 })], "x = {x}");
        for (locale, text) in [(Locale::En, en), (Locale::Ja, ja)] {
            let states = demo_walk(&pkg, &guided, locale);
            let approach = states.iter().find(|s| matches!(s.phase, TripPhase::Transition { stage: RideStage::Approach, .. })).expect("approach stage");
            assert_eq!(approach.banner.primary.text, text);
            assert_eq!(approach.transition.as_ref().unwrap().bank, Some(EscalatorBank { index, count: 3 }));
        }
    }
}

#[test]
fn a_lone_escalator_is_no_bank() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -20.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "landing");
    g.node(3, 0.0, 12.0, LEVEL_2F, "landing");
    // An escalator nearby but running the other way across the hall.
    g.node(4, 3.0, 0.0, LEVEL_1F, "landing");
    g.node(5, 15.0, 0.0, LEVEL_2F, "landing");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "es-a" }));
    g.edge(4, 5, json!({ "connector": "escalator", "step_free": false, "one_way": true, "asset_id": "es-b" }));
    g.edge(1, 4, json!({}));
    let pkg = open(&station(&g, Vec::new()));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    assert_eq!(escalator_banks(&pkg, &guided), [None]);
}

#[test]
fn standing_side_rides_along_on_escalators() {
    for (side, expected, en) in
        [("left", Some(EscalatorStandSide::Left), Some("Stand on the left")), ("right", Some(EscalatorStandSide::Right), Some("Stand on the right"))]
            .into_iter()
            .chain([("", None, None)])
    {
        let conventions = (!side.is_empty()).then(|| json!({ "escalator_stand_side": side }));
        let pkg = bank_station(0.0, conventions);
        let guided = guide(&pkg, 1, 2, Profile::Fastest);
        let states = demo_walk(&pkg, &guided, Locale::En);
        let riding =
            states.iter().find(|s| matches!(s.phase, TripPhase::Transition { stage: RideStage::Board | RideStage::Riding, .. })).expect("riding stage");
        assert_eq!(riding.transition.as_ref().unwrap().stand_side, expected);
        if let Some(en) = en {
            assert_eq!(riding.banner.lookahead.as_ref().map(|l| l.text.text.as_str()), Some(en));
        }
    }
}

/// South-to-north approach to an elevator at the origin; the 2F corridor runs west.
fn elevator_station(elevator: Value, pois: Vec<Value>) -> Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -20.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    g.node(4, -20.0, 0.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({}));
    let mut extra = json!({ "connector": "elevator", "asset_id": "ev-x", "width_m": 0.9, "boarding_s": 6.0 });
    for (k, v) in elevator.as_object().unwrap() {
        extra[k] = v.clone();
    }
    g.edge(2, 3, extra);
    g.edge(3, 4, json!({}));
    open(&station(&g, pois))
}

fn stage_texts(states: &[NavState], stage: RideStage) -> Vec<String> {
    states.iter().filter(|s| matches!(s.phase, TripPhase::Transition { stage: st, .. } if st == stage)).map(|s| s.banner.primary.text.clone()).collect()
}

#[test]
fn elevator_banners_board_alight_and_orient_by_the_exit_bearing() {
    let pkg = elevator_station(json!({ "start_bearing_deg": 180.0, "end_bearing_deg": 0.0 }), Vec::new());
    let guided = guide(&pkg, 1, 4, Profile::StepFree);
    let en = demo_walk(&pkg, &guided, Locale::En);
    assert!(stage_texts(&en, RideStage::Approach).iter().all(|t| t == "Elevator to 2F"), "{:?}", stage_texts(&en, RideStage::Approach));
    assert!(stage_texts(&en, RideStage::Board).iter().all(|t| t == "Board for 2F"));
    assert!(stage_texts(&en, RideStage::Waiting).iter().all(|t| t == "Waiting for elevator to 2F"));
    assert_eq!(stage_texts(&en, RideStage::Alight).first().map(String::as_str), Some("2F · turn left"));
    assert_eq!(stage_texts(&en, RideStage::Orient).first().map(String::as_str), Some("Turn left as you exit"));

    let ja = demo_walk(&pkg, &guided, Locale::Ja);
    assert!(stage_texts(&ja, RideStage::Board).iter().all(|t| t == "乗って2Fへ"));
    assert_eq!(stage_texts(&ja, RideStage::Alight).first().map(String::as_str), Some("2Fです・降りて左へ"));
    assert_eq!(stage_texts(&ja, RideStage::Orient).first().map(String::as_str), Some("降りて左へ"));

    // Walking it back down, the authored start bearing faces south: straight on.
    let down = demo_walk(&pkg, &guide(&pkg, 4, 1, Profile::StepFree), Locale::En);
    assert_eq!(stage_texts(&down, RideStage::Alight).first().map(String::as_str), Some("1F · continue straight"));
}

#[test]
fn elevator_orient_names_the_landmark_off_the_doors() {
    let mut g = GraphAuthor::new();
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    let lockers = g.poi("poi-lockers", json!({ "ja": "ロッカー", "en": "Lockers" }), "locker", LEVEL_2F, (1.0, 2.0), 3);
    let pkg = elevator_station(json!({ "end_bearing_deg": 0.0 }), vec![lockers]);
    let states = demo_walk(&pkg, &guide(&pkg, 1, 4, Profile::StepFree), Locale::En);
    assert_eq!(stage_texts(&states, RideStage::Orient).first().map(String::as_str), Some("Turn left at Lockers"));
    let orient = states.iter().find(|s| matches!(s.phase, TripPhase::Transition { stage: RideStage::Orient, .. })).unwrap();
    assert_eq!(orient.banner.anchors[0].as_deref(), Some("poi-lockers"));
}

#[test]
fn every_banner_on_the_demo_and_random_stations_obeys_the_rules() {
    let demo = open(&demo_station(&DemoOptions::v1_1()));
    let mut walks = vec![(demo.clone(), guide(&demo, 100, 241, Profile::StepFree)), (demo.clone(), guide(&demo, 241, 305, Profile::StepFree))];
    for seed in 1..=6 {
        let pkg = open(&random_station(seed, 3, 5, 4));
        let nodes = pkg.graph().node_count() as u32;
        let ids: Vec<u32> = (0..nodes).map(|n| pkg.graph().node_id(n)).collect();
        let (from, to) = (ids[0], ids[ids.len() - 1]);
        let mut session = NavSession::new(pkg.clone());
        let request = RouteRequest::new(pkg.graph().node_index(from).unwrap(), pkg.graph().node_index(to).unwrap(), Profile::Fastest);
        if let Ok(RouteOutcome::Route(route)) = session.route(&request, NOW_MS) {
            walks.push((pkg.clone(), session.guide(&route, &Labels::default())));
        }
    }
    assert!(walks.len() >= 4, "enough walks to sweep");
    for (pkg, guided) in &walks {
        for locale in [Locale::En, Locale::Ja] {
            for state in demo_walk(pkg, guided, locale) {
                assert_banner_rules(&state.banner);
                assert!(serde_json::to_string(&state).unwrap().len() <= 2048);
            }
        }
    }
}

/// A single-door lift at the origin, entered from `from` on 1F; the 2F
/// corridor runs `corridor` from the doors.
fn one_door_lift(from: (f64, f64), exit_bearing: f64, corridor: &[(f64, f64)], pois: impl Fn(&GraphAuthor) -> Vec<Value>) -> Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    g.node(1, from.0, from.1, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "elevator", "asset_id": "ev-x", "width_m": 0.9, "boarding_s": 6.0, "end_bearing_deg": exit_bearing }));
    let mut prev = 3;
    for (k, &(x, y)) in corridor.iter().enumerate() {
        let id = 4 + k as u64;
        g.node(id, x, y, LEVEL_2F, "walk");
        g.edge(prev, id, json!({}));
        prev = id;
    }
    let pois = pois(&g);
    open(&station(&g, pois))
}

#[test]
fn a_landmark_off_the_lift_is_read_along_the_exit_axis_never_behind_the_shaft() {
    // Doors open south; the corridor runs west, so the first move is a right turn.
    // Approached from the south (the doors face back the way you came) and from the west.
    for from in [(0.0, -20.0), (-20.0, 0.0)] {
        let pkg = one_door_lift(from, 180.0, &[(-20.0, 0.0)], |g| {
            let mut behind = g.poi("poi-behind", json!({ "ja": "北口", "en": "North Exit" }), "exit", LEVEL_2F, (0.0, 2.0), 3);
            behind["salience"] = json!(1.0);
            let front = g.poi("poi-front", json!({ "ja": "ロッカー", "en": "Lockers" }), "locker", LEVEL_2F, (0.5, -2.0), 3);
            vec![behind, front]
        });
        let guided = guide(&pkg, 1, 4, Profile::StepFree);
        let exit = guided.transitions[0].step_indices.last().unwrap() + 1;
        assert_eq!(guided.steps[exit].maneuver, Maneuver::TurnRight, "from {from:?}");
        let picked = select(&pkg, &LandmarkIndex::build(&pkg), &guided);
        let lm = picked[exit].as_ref().expect("the POI in front of the doors");
        assert_eq!((lm.id.as_str(), lm.relation), ("poi-front", Relation::At), "from {from:?}");

        let states = demo_walk(&pkg, &guided, Locale::En);
        assert_eq!(stage_texts(&states, RideStage::Orient).first().map(String::as_str), Some("Turn right at Lockers"), "from {from:?}");

        // Behind the shaft only: nothing to name, and certainly not "after".
        let pkg = one_door_lift(from, 180.0, &[(-20.0, 0.0)], |g| {
            vec![g.poi("poi-behind", json!({ "ja": "北口", "en": "North Exit" }), "exit", LEVEL_2F, (-1.0, 3.0), 3)]
        });
        let guided = guide(&pkg, 1, 4, Profile::StepFree);
        assert_eq!(select(&pkg, &LandmarkIndex::build(&pkg), &guided)[exit], None, "from {from:?}");
    }
}

#[test]
fn alight_and_orient_never_repeat_the_primary_or_say_doors_behind() {
    // Rear doors: in on the south face, out on the north. Left at the doors,
    // then right 8 m later.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, -20.0, LEVEL_1F, "walk");
    g.node(2, 0.0, 0.0, LEVEL_1F, "elevator");
    g.node(3, 0.0, 0.0, LEVEL_2F, "elevator");
    g.node(4, -8.0, 0.0, LEVEL_2F, "walk");
    g.node(5, -8.0, 20.0, LEVEL_2F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "elevator", "asset_id": "ev-x", "width_m": 0.9, "boarding_s": 6.0, "door_hint": { "entry": "front", "exit": "rear" } }));
    g.edge(3, 4, json!({}));
    g.edge(4, 5, json!({}));
    let lockers = g.poi("poi-lockers", json!({ "ja": "ロッカー", "en": "Lockers" }), "locker", LEVEL_2F, (1.0, 2.0), 3);
    let pkg = open(&station(&g, vec![lockers]));
    let guided = guide(&pkg, 1, 5, Profile::StepFree);
    let states = demo_walk(&pkg, &guided, Locale::En);
    let lookahead = |s: &NavState| s.banner.lookahead.as_ref().map(|l| l.text.text.clone());

    let riding: Vec<_> = states.iter().filter(|s| matches!(s.phase, TripPhase::Transition { stage: RideStage::Board | RideStage::Riding, .. })).collect();
    assert!(!riding.is_empty() && riding.iter().all(|s| lookahead(s).as_deref() == Some("Doors open behind you")));

    let off: Vec<_> = states.iter().filter(|s| matches!(s.phase, TripPhase::Transition { stage: RideStage::Alight | RideStage::Orient, .. })).collect();
    assert!(off.iter().any(|s| matches!(s.phase, TripPhase::Transition { stage: RideStage::Orient, .. })));
    for s in &off {
        let look = lookahead(s);
        assert_ne!(look.as_deref(), Some("Doors open behind you"), "{:?}", s.phase);
        assert_ne!(look.as_deref(), Some(s.banner.primary.text.as_str()), "{:?}", s.phase);
        // The move after the first one, 8 m on.
        assert_eq!(look.as_deref(), Some("Turn right"), "{:?}", s.phase);
        // The banner arrow is the first move off, as the ribbon bends.
        assert_eq!(s.banner.glyph, knz_nav::Glyph::TurnLeft, "{:?}", s.phase);
    }
    assert_eq!(stage_texts(&states, RideStage::Orient).first().map(String::as_str), Some("Turn left at Lockers"));

    // With nothing close behind the first move, nothing is shown at all.
    let pkg = elevator_station(json!({ "end_bearing_deg": 0.0, "door_hint": { "entry": "front", "exit": "rear" } }), Vec::new());
    for s in demo_walk(&pkg, &guide(&pkg, 1, 4, Profile::StepFree), Locale::En) {
        if matches!(s.phase, TripPhase::Transition { stage: RideStage::Alight | RideStage::Orient, .. }) {
            assert_eq!(s.banner.lookahead, None, "{:?}: {:?}", s.phase, s.banner.primary.text);
        }
    }
}

#[test]
fn fare_gate_named_only_in_the_graph_still_shows_its_sign_name() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 22.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 40.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-a", "name": { "ja": "中央改札", "en": "Central Gate" } }));
    g.edge(3, 4, json!({ "fare_zone_id": "paid-a" }));
    let pkg = open(&station(&g, Vec::new()));
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    let en = demo_walk(&pkg, &guided, Locale::En);
    let gate = en.iter().find(|s| s.banner.primary.text == "Enter through Central Gate").expect("gate banner");
    assert_eq!(gate.banner.anchor_ja.as_deref(), Some("中央改札"));
    let ja = demo_walk(&pkg, &guided, Locale::Ja);
    assert!(ja.iter().all(|s| s.banner.anchor_ja.is_none()), "already in Japanese");
}

#[test]
fn step_through_starts_on_the_start_step_not_the_first_turn() {
    let g = corner();
    let pkg = open(&station(&g, vec![poi(&g, "poi-info", "案内所", "Info Desk", "information", (31.0, -3.0))]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    assert_eq!(guided.steps[0].maneuver, Maneuver::Start);
    let trip = start(&pkg, guided, Locale::En, NavMode::StepThrough);
    let banner = &trip.state().banner;
    assert_eq!(trip.state().step_index, 0);
    assert_eq!(banner.glyph, knz_nav::Glyph::Start);
    assert_eq!(banner.anchors[0], None, "the start names no landmark");
    assert_eq!(banner.anchor_ja, None);
    assert_eq!(trip.nav_view().anchors[0], u32::MAX);
}

#[test]
fn arrival_keeps_its_verb_when_the_destination_name_is_long() {
    let g = corner();
    let pkg = open(&station(&g, Vec::new()));
    let labels = Labels {
        origin: Labels::default().origin,
        destination: knz_core::package::manifest::L10n::new("とても長い名前の待合スペース北側", "Extraordinarily Long Waiting Lounge North"),
    };
    let mut session = NavSession::new(pkg.clone());
    let overlay = json!({ "station_id": "demo-central", "generated_at": rfc3339(NOW_MS - 60_000), "valid_until": rfc3339(NOW_MS + 900_000), "outages": [] });
    session.apply_overlay_json(&serde_json::to_vec(&overlay).unwrap()).unwrap();
    let graph = pkg.graph();
    let request = RouteRequest::new(graph.node_index(1).unwrap(), graph.node_index(3).unwrap(), Profile::Fastest);
    let RouteOutcome::Route(route) = session.route(&request, NOW_MS).unwrap() else { panic!("route") };
    let guided = session.guide(&route, &labels);
    for (locale, verb) in [(Locale::Ja, "に到着"), (Locale::En, "Arrive at ")] {
        let states = demo_walk(&pkg, &guided, locale);
        let arrive: Vec<_> = states.iter().filter(|s| matches!(s.phase, TripPhase::Arriving | TripPhase::Arrived)).collect();
        assert!(!arrive.is_empty());
        for s in arrive {
            let t = &s.banner.primary.text;
            assert!(t.contains('…') && (t.ends_with(verb) || t.starts_with(verb)), "{locale:?}: {t:?}");
            assert_banner_rules(&s.banner);
            let expect_ja = (locale == Locale::En).then_some("とても長い名前の待合スペース北側");
            assert_eq!(s.banner.anchor_ja.as_deref(), expect_ja);
        }
    }
}

#[test]
fn five_language_demo_walk_ja_hira_spoken_category_name_and_honest_anchor_ja() {
    let g = corner();
    // Landmark with all 5 languages + ja-Hira reading at the turn vertex.
    let mut gate_shop = g.poi(
        "poi-bookshop",
        json!({
            "ja": "東口書店",
            "en": "East Exit Books",
            "zh-Hant": "東口書店",
            "zh-Hans": "东口书店",
            "ko": "동쪽 서점",
            "ja-Hira": "ひがしぐちしょてん",
        }),
        "shop",
        LEVEL_1F,
        (30.0, -3.0),
        2,
    );
    gate_shop["salience"] = json!(0.95);
    let pkg = open(&station(&g, vec![gate_shop]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);

    for locale in Locale::ALL {
        let states = demo_walk(&pkg, &guided, locale);
        assert!(!states.is_empty());
        for s in &states {
            assert_eq!(s.locale, locale);
            assert_eq!(s.banner.primary.lang, locale.tag());
            assert_banner_rules(&s.banner);
        }
        let turn = states
            .iter()
            .find(|s| matches!(s.phase, TripPhase::Guiding { .. }) && s.banner.anchors[0].as_deref() == Some("poi-bookshop"))
            .expect("turn banner names poi-bookshop");
        match locale {
            Locale::Ja => {
                assert_eq!(turn.banner.primary.text, "東口書店で左へ");
                assert_eq!(turn.banner.anchor_ja, None);
            }
            Locale::En => {
                assert_eq!(turn.banner.primary.text, "Turn left at East Exit Books");
                assert_eq!(turn.banner.anchor_ja.as_deref(), Some("東口書店"));
            }
            Locale::ZhHant => {
                assert_eq!(turn.banner.primary.text, "在東口書店左轉");
                // Display text equals the physical Japanese sign -> anchor_ja suppressed.
                assert_eq!(turn.banner.anchor_ja, None);
            }
            Locale::ZhHans => {
                assert_eq!(turn.banner.primary.text, "在东口书店左转");
                assert_eq!(turn.banner.anchor_ja.as_deref(), Some("東口書店"));
            }
            Locale::Ko => {
                assert_eq!(turn.banner.primary.text, "동쪽 서점에서 좌회전");
                assert_eq!(turn.banner.anchor_ja.as_deref(), Some("東口書店"));
            }
        }
    }

    // Japanese cues use ja-Hira reading for TTS while visual banner keeps Kanji.
    let mut ja_trip = start(&pkg, guided.clone(), Locale::Ja, NavMode::Demo);
    let mut spoken_texts: Vec<String> = Vec::new();
    for tick in 1..=2_000 {
        let state = ja_trip.tick(&pkg, tick * 250).clone();
        for cue in &state.cues {
            if let Some(spoken) = &cue.spoken {
                assert_eq!(spoken.lang, "ja");
                spoken_texts.push(spoken.text.clone());
            }
        }
        if matches!(state.phase, TripPhase::Arrived) {
            break;
        }
    }
    assert!(spoken_texts.iter().any(|t| t == "ひがしぐちしょてんで左へ"), "Japanese TTS cue should use ja-Hira reading: {spoken_texts:?}");

    // Cross-language category_name resolution from CompactL10n when POI name lacks ko/zh.
    let mut restroom = g.poi("poi-wc", json!({ "ja": "トイレ", "en": "Restroom" }), "restroom", LEVEL_1F, (24.0, -2.0), 2);
    restroom["category_name"] = json!({
        "ja": "トイレ",
        "en": "Restroom",
        "zh-Hant": "洗手間",
        "zh-Hans": "洗手间",
        "ko": "화장실",
    });
    restroom["salience"] = json!(0.9);
    let pkg2 = open(&station(&g, vec![restroom]));
    let guided2 = guide(&pkg2, 1, 3, Profile::Fastest);
    let ko_states = demo_walk(&pkg2, &guided2, Locale::Ko);
    let ko_turn = ko_states.iter().find(|s| s.banner.anchors[0].as_deref() == Some("poi-wc")).expect("ko turn banner");
    // 화장실 ends in ㄹ batchim -> Eul is 을 ("화장실을 지나 좌회전")!
    assert_eq!(ko_turn.banner.primary.text, "화장실을 지나 좌회전");
    assert_eq!(ko_turn.banner.anchor_ja.as_deref(), Some("トイレ"));

    let zh_states = demo_walk(&pkg2, &guided2, Locale::ZhHans);
    let zh_turn = zh_states.iter().find(|s| s.banner.anchors[0].as_deref() == Some("poi-wc")).expect("zh-Hans turn banner");
    assert_eq!(zh_turn.banner.primary.text, "过了洗手间左转");
    assert_eq!(zh_turn.banner.anchor_ja.as_deref(), Some("トイレ"));
}

#[test]
fn generic_poi_with_sign_code_shows_code_not_category_name_across_all_locales() {
    let g = corner();
    let mut shop = g.poi("poi-shop-s4", json!({ "ja": "店舗", "en": "Shop", "_generic": true }), "shop", LEVEL_1F, (31.0, -2.0), 2);
    shop["signage_code"] = json!("S4");
    shop["category_name"] = json!({
        "ja": "店舗",
        "en": "Shop",
        "zh-Hant": "商店",
        "zh-Hans": "商店",
        "ko": "매장",
    });
    let pkg = open(&station(&g, vec![shop]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);

    for (locale, expected) in
        [(Locale::Ja, "S4で左へ"), (Locale::En, "Turn left at S4"), (Locale::ZhHant, "在S4左轉"), (Locale::ZhHans, "在S4左转"), (Locale::Ko, "S4에서 좌회전")]
    {
        let trip = start(&pkg, guided.clone(), locale, NavMode::Live);
        let banner = &trip.state().banner;
        assert_eq!(banner.primary.text, expected, "locale {locale:?} must show sign code S4, not category_name");
        assert_eq!(banner.anchor_ja, None, "locale {locale:?} shows S4 directly so anchor_ja is omitted");
        assert_banner_rules(banner);
    }
}

#[test]
fn directional_gate_banners_distinguish_enter_exit_and_transfer_in_all_locales() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 22.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 50.0, 0.0, LEVEL_1F, "gate");
    g.node(5, 52.0, 0.0, LEVEL_1F, "gate");
    g.node(6, 80.0, 0.0, LEVEL_1F, "gate");
    g.node(7, 82.0, 0.0, LEVEL_1F, "gate");
    g.node(8, 100.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-enter" }));
    g.edge(3, 4, json!({ "fare_zone_id": "zone-a" }));
    g.edge(4, 5, json!({ "fare_gate": true, "asset_id": "gate-xfer" }));
    g.edge(5, 6, json!({ "fare_zone_id": "zone-b" }));
    g.edge(6, 7, json!({ "fare_gate": true, "asset_id": "gate-exit" }));
    g.edge(7, 8, json!({}));

    let pkg = open(&station(&g, Vec::new()));
    let enter_route = guide(&pkg, 1, 4, Profile::Fastest);
    let transfer_route = guide(&pkg, 3, 6, Profile::Fastest);
    let exit_route = guide(&pkg, 5, 8, Profile::Fastest);

    for (locale, enter, transfer, exit) in [
        (Locale::Ja, "改札から入場", "乗り換え改札を通る", "改札から出場"),
        (Locale::En, "Enter through the gate", "Through the transfer gate", "Exit through the gate"),
        (Locale::ZhHant, "從驗票閘門進站", "通過轉乘閘門", "從驗票閘門出站"),
        (Locale::ZhHans, "从检票闸机进站", "通过换乘闸机", "从检票闸机出站"),
        (Locale::Ko, "개찰구로 입장", "환승 개찰구 통과", "개찰구로 퇴장"),
    ] {
        for (route, expected) in [(&enter_route, enter), (&transfer_route, transfer), (&exit_route, exit)] {
            let states = demo_walk(&pkg, route, locale);
            for s in &states {
                assert_banner_rules(&s.banner);
            }
            let primaries: Vec<&str> = states.iter().map(|s| s.banner.primary.text.as_str()).collect();
            assert!(primaries.contains(&expected), "{locale:?} missing {expected:?} in {primaries:?}");
        }
    }
}

#[test]
fn ic_only_gate_surfaces_warning_on_banner_and_prepare_cue_once() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 40.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 42.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 60.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-ic", "ic_only": true, "name": { "ja": "東改札", "en": "East Gate" } }));
    g.edge(3, 4, json!({ "fare_zone_id": "zone-a" }));

    let pkg = open(&station(&g, Vec::new()));
    let guided = guide(&pkg, 1, 4, Profile::Fastest);
    let gate_step = guided.steps.iter().position(|s| s.maneuver == Maneuver::PassTicketGate).expect("gate step") as u32;

    for (locale, expected_warn, expected_spoken) in [
        (Locale::Ja, "ICカード専用改札です", "東改札から入場。ICカード専用改札です"),
        (Locale::En, "IC cards only", "Enter through East Gate. IC cards only"),
        (Locale::ZhHant, "僅限IC卡閘門", "從東改札進站。僅限IC卡閘門"),
        (Locale::ZhHans, "仅限IC卡闸机", "从東改札进站。仅限IC卡闸机"),
        (Locale::Ko, "IC카드 전용 개찰구", "East Gate로 입장. IC카드 전용 개찰구"),
    ] {
        let states = demo_walk(&pkg, &guided, locale);
        for s in &states {
            assert_banner_rules(&s.banner);
        }
        // Cruise stage (> 25 m away) must NOT prematurely show the IC-only warning lookahead.
        let cruise = states.iter().find(|s| matches!(s.phase, TripPhase::Guiding { maneuver, stage: knz_nav::ManeuverStage::Cruise } if maneuver == gate_step));
        assert!(cruise.is_some(), "{locale:?} should have a Cruise state for the gate");
        assert!(
            cruise.unwrap().banner.lookahead.as_ref().is_none_or(|l| l.text.text != expected_warn),
            "{locale:?} Cruise should not show IC-only warning yet"
        );

        // Prepare stage (~25 m away) surfaces the warning on the banner with Glyph::Warning.
        let prepare_banner = states
            .iter()
            .find(|s| matches!(s.phase, TripPhase::Guiding { maneuver, stage: knz_nav::ManeuverStage::Prepare } if maneuver == gate_step))
            .expect("prepare state");
        let la = prepare_banner.banner.lookahead.as_ref().expect("IC-only banner lookahead");
        assert_eq!(la.glyph, knz_nav::Glyph::Warning);
        assert_eq!(la.text.text, expected_warn);

        // Prepare cue emits ONCE with the combined spoken string and Alerts voice level.
        let prep_cues: Vec<_> =
            states.iter().flat_map(|s| s.cues.iter()).filter(|c| c.kind == knz_nav::CueKind::Prepare && c.step_index == Some(gate_step)).collect();
        assert_eq!(prep_cues.len(), 1, "{locale:?} must emit exactly 1 Prepare cue without spamming");
        assert_eq!(prep_cues[0].voice_level, knz_nav::VoiceLevel::Alerts);
        assert_eq!(prep_cues[0].spoken.as_ref().map(|s| s.text.as_str()), Some(expected_spoken));
    }
}

#[test]
fn ic_only_gate_imminent_bypass_emits_alert_once_without_duplicating_after_prepare() {
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(5, 35.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 40.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 42.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 60.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 5, json!({}));
    g.edge(5, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-ic", "ic_only": true, "name": { "ja": "東改札", "en": "East Gate" } }));
    g.edge(3, 4, json!({ "fare_zone_id": "zone-a" }));

    let pkg = open(&station(&g, Vec::new()));
    let close_route = guide(&pkg, 5, 4, Profile::Fastest);
    let far_route = guide(&pkg, 1, 4, Profile::Fastest);
    let close_gate = close_route.steps.iter().position(|s| s.maneuver == Maneuver::PassTicketGate).expect("close gate step") as u32;
    let far_gate = far_route.steps.iter().position(|s| s.maneuver == Maneuver::PassTicketGate).expect("far gate step") as u32;

    let collect_cues = |guided: &GuidedRoute, locale: Locale| -> Vec<knz_nav::Cue> {
        let mut trip = start(&pkg, guided.clone(), locale, NavMode::Demo);
        let mut cues = Vec::new();
        for tick in 1..=2_000 {
            let state = trip.tick(&pkg, tick * 250).clone();
            cues.extend(state.cues);
            if matches!(state.phase, TripPhase::Arrived) {
                return cues;
            }
        }
        panic!("demo walk never arrived");
    };

    for (locale, concise, warned) in [
        (Locale::Ja, "東改札から入場", "東改札から入場。ICカード専用改札です"),
        (Locale::En, "Enter through East Gate", "Enter through East Gate. IC cards only"),
        (Locale::ZhHant, "從東改札進站", "從東改札進站。僅限IC卡閘門"),
        (Locale::ZhHans, "从東改札进站", "从東改札进站。仅限IC卡闸机"),
        (Locale::Ko, "East Gate로 입장", "East Gate로 입장. IC카드 전용 개찰구"),
    ] {
        // Case 1: Starting <= 8 m (5 m) from the IC-only gate bypasses Prepare;
        // Imminent must emit the IcOnlyGate spoken alert ONCE at VoiceLevel::Alerts.
        let close_cues = collect_cues(&close_route, locale);
        let close_prep: Vec<_> = close_cues.iter().filter(|c| c.kind == knz_nav::CueKind::Prepare && c.step_index == Some(close_gate)).collect();
        let close_imm: Vec<_> = close_cues.iter().filter(|c| c.kind == knz_nav::CueKind::Imminent && c.step_index == Some(close_gate)).collect();
        assert!(close_prep.is_empty(), "{locale:?} starting <= 8 m should bypass Prepare");
        assert_eq!(close_imm.len(), 1, "{locale:?} must emit exactly 1 Imminent cue");
        assert_eq!(close_imm[0].voice_level, knz_nav::VoiceLevel::Alerts);
        assert_eq!(close_imm[0].spoken.as_ref().map(|s| s.text.as_str()), Some(warned));

        // Case 2: Starting > 8 m (40 m) from the IC-only gate emits the alert at Prepare
        // and keeps Imminent concise at VoiceLevel::Full without repeating the warning.
        let far_cues = collect_cues(&far_route, locale);
        let far_prep: Vec<_> = far_cues.iter().filter(|c| c.kind == knz_nav::CueKind::Prepare && c.step_index == Some(far_gate)).collect();
        let far_imm: Vec<_> = far_cues.iter().filter(|c| c.kind == knz_nav::CueKind::Imminent && c.step_index == Some(far_gate)).collect();
        assert_eq!(far_prep.len(), 1, "{locale:?} must emit exactly 1 Prepare cue");
        assert_eq!(far_prep[0].voice_level, knz_nav::VoiceLevel::Alerts);
        assert_eq!(far_prep[0].spoken.as_ref().map(|s| s.text.as_str()), Some(warned));
        assert_eq!(far_imm.len(), 1, "{locale:?} must emit exactly 1 Imminent cue");
        assert_eq!(far_imm[0].voice_level, knz_nav::VoiceLevel::Full);
        assert_eq!(far_imm[0].spoken.as_ref().map(|s| s.text.as_str()), Some(concise));
    }
}

// ------------------------------------ PR-NAV1: wall-occlusion / line-of-sight landmark filtering

#[test]
fn wall_occluded_poi_behind_solid_wall_or_long_detour_is_rejected() {
    // Main route: east along y = 0 from (0, 0) to (30, 0), then north to (30, 30).
    // Parallel corridor behind a solid wall at y = -4: connected only via a 40 m detour
    // around the west end (0, 0) -> (0, -4) -> (30, -4) = 64 m walk from corner (30, 0)
    // (exceeds max_walk = min(4 * 2.2 + 6, 32) = 14.8 m), PLUS a disconnected corridor at y = -5.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 30.0, 30.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));

    // Detour corridor behind solid wall: 1 -> 10(0,-4) -> 11(30,-4) (walk distance from node 2 is 64 m!).
    g.node(10, 0.0, -4.0, LEVEL_1F, "walk");
    g.node(11, 30.0, -4.0, LEVEL_1F, "walk");
    g.edge(1, 10, json!({}));
    g.edge(10, 11, json!({}));

    // Completely disconnected corridor behind wall: 20(20,-4) -> 21(35,-4).
    g.node(20, 20.0, -4.0, LEVEL_1F, "walk");
    g.node(21, 35.0, -4.0, LEVEL_1F, "walk");
    g.edge(20, 21, json!({}));

    // High-salience POI 4 m laterally across the solid wall on the detour corridor: inside the turn cone,
    // yet unreachable within max_walk -> MUST be rejected!
    let mut behind_detour = g.poi("poi-behind-detour", json!({ "ja": "裏側売店", "en": "Back Shop" }), "information", LEVEL_1F, (30.0, -4.0), 11);
    behind_detour["salience"] = json!(1.0);
    let mut behind_disconnected = g.poi("poi-behind-disc", json!({ "ja": "別室案内", "en": "Other Hall" }), "information", LEVEL_1F, (29.0, -4.0), 20);
    behind_disconnected["salience"] = json!(1.0);

    // 1. With only wall-occluded POIs in the turn cone, no landmark is selected.
    let pkg_blocked = open(&station(&g, vec![behind_detour.clone(), behind_disconnected.clone()]));
    let guided_blocked = guide(&pkg_blocked, 1, 3, Profile::Fastest);
    let turn_idx = guided_blocked.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(select(&pkg_blocked, &LandmarkIndex::build(&pkg_blocked), &guided_blocked)[turn_idx], None);

    // 2. Same for mid-leg confirmation on a 40 m straight corridor: POI 4 m behind wall on disconnected corridor is rejected.
    let mut mg = GraphAuthor::new();
    mg.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    mg.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    mg.node(3, 40.0, 0.0, LEVEL_1F, "walk");
    mg.edge(1, 2, json!({}));
    mg.edge(2, 3, json!({}));
    mg.node(10, 20.0, 4.0, LEVEL_1F, "walk");
    mg.node(11, 40.0, 4.0, LEVEL_1F, "walk");
    mg.edge(10, 11, json!({}));
    let mid_occluded = mg.poi("poi-mid-wall", json!({ "ja": "壁向こう", "en": "Behind Wall" }), "information", LEVEL_1F, (20.0, 4.0), 10);
    let pkg_mid = open(&station(&mg, vec![mid_occluded]));
    let guided_mid = guide(&pkg_mid, 1, 3, Profile::Fastest);
    let cont_idx = guided_mid.steps.iter().position(|s| s.maneuver == Maneuver::Continue).expect("continue step");
    assert_eq!(select(&pkg_mid, &LandmarkIndex::build(&pkg_mid), &guided_mid)[cont_idx], None);

    // 3. Adding a direct concourse link (length 4 m <= max_walk) makes the POI visible!
    g.edge(2, 11, json!({}));
    let pkg_open = open(&station(&g, vec![behind_detour]));
    let guided_open = guide(&pkg_open, 1, 3, Profile::Fastest);
    let turn_idx = guided_open.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(
        select(&pkg_open, &LandmarkIndex::build(&pkg_open), &guided_open)[turn_idx].as_ref().map(|l| l.id.as_str()),
        Some("poi-behind-detour")
    );
}

#[test]
fn opposite_fare_zone_poi_is_rejected_at_turn() {
    // Route stays in unpaid concourse (1 -> 2 -> 3). Right next to the corner (2 m away),
    // a paid-zone restroom sits behind a fare gate curtain (`2 -> 10` is a fare gate into `zone-a`).
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 30.0, 30.0, LEVEL_1F, "walk");
    g.node(10, 30.0, -2.0, LEVEL_1F, "gate");
    g.node(11, 30.0, -5.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(2, 10, json!({ "fare_gate": true, "asset_id": "gate-side" }));
    g.edge(10, 11, json!({ "fare_zone_id": "zone-a" }));

    // Restroom inside paid `zone-a` only 1.5 m from the turn vertex: MUST be rejected despite close Euclidean distance!
    let mut paid_wc = g.poi("poi-paid-wc", json!({ "ja": "改札内トイレ", "en": "Paid Restroom" }), "restroom", LEVEL_1F, (30.0, -1.5), 11);
    paid_wc["salience"] = json!(1.0);

    let pkg = open(&station(&g, vec![paid_wc.clone()]));
    let guided = guide(&pkg, 1, 3, Profile::Fastest);
    let turn_idx = guided.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(select(&pkg, &LandmarkIndex::build(&pkg), &guided)[turn_idx], None);

    // A same-zone unpaid shop beside the corner IS selected while the paid restroom stays rejected.
    let unpaid_shop = g.poi("poi-unpaid-shop", json!({ "ja": "売店", "en": "Concourse Shop" }), "shop", LEVEL_1F, (29.0, 2.5), 2);
    let pkg2 = open(&station(&g, vec![paid_wc, unpaid_shop]));
    let guided2 = guide(&pkg2, 1, 3, Profile::Fastest);
    let turn_idx2 = guided2.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(
        select(&pkg2, &LandmarkIndex::build(&pkg2), &guided2)[turn_idx2].as_ref().map(|l| l.id.as_str()),
        Some("poi-unpaid-shop")
    );
}

#[test]
fn back_facing_frontage_shop_is_rejected_while_front_facing_shop_is_selected() {
    let g = corner();

    // Back-facing shop: interior at (30, -2.5), frontage opens SOUTH to (30, -4.5) away from viewer at (30, 0).
    let mut back_facing = g.poi("poi-back-shop", json!({ "ja": "裏向き店舗", "en": "Back-Facing Shop" }), "information", LEVEL_1F, (30.0, -2.5), 2);
    let (bf_lon, bf_lat) = g.geo.lon_lat(30.0, -4.5);
    back_facing["frontage"] = json!([bf_lon, bf_lat]);
    back_facing["salience"] = json!(1.0);

    // Alone, back-facing shop is rejected.
    assert_eq!(corner_landmark(vec![back_facing.clone()]), None);

    // Front-facing shop: interior at (30, -5.0), frontage opens NORTH to (30, -2.5) toward viewer at (30, 0).
    let mut front_facing = g.poi("poi-front-shop", json!({ "ja": "表向き店舗", "en": "Front-Facing Shop" }), "shop", LEVEL_1F, (30.0, -5.0), 2);
    let (ff_lon, ff_lat) = g.geo.lon_lat(30.0, -2.5);
    front_facing["frontage"] = json!([ff_lon, ff_lat]);

    assert_eq!(corner_landmark(vec![back_facing, front_facing]).unwrap().0, "poi-front-shop");
}

#[test]
fn thin_partition_wall_poi_within_1_5m_without_frontage_is_rejected() {
    // Main route: east along y = 0 from (0, 0) to (30, 0), then north to (30, 30).
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 30.0, 30.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));

    // Parallel corridor just 1.5 m across a thin partition wall, connected only via a > 60 m detour.
    g.node(10, 0.0, -1.5, LEVEL_1F, "walk");
    g.node(11, 30.0, -1.5, LEVEL_1F, "walk");
    g.edge(1, 10, json!({}));
    g.edge(10, 11, json!({}));

    // Disconnected parallel corridor 1.5 m across the same thin partition wall.
    g.node(20, 20.0, -1.5, LEVEL_1F, "walk");
    g.node(21, 30.0, -1.5, LEVEL_1F, "walk");
    g.edge(20, 21, json!({}));

    // Same-zone POIs without frontage_xy located 1.5 m across the partition wall MUST be rejected.
    let mut detour_poi = g.poi("poi-thin-detour", json!({ "ja": "壁裏案内", "en": "Detour Desk" }), "information", LEVEL_1F, (30.0, -1.5), 11);
    detour_poi["salience"] = json!(1.0);
    let mut disc_poi = g.poi("poi-thin-disc", json!({ "ja": "別廊下案内", "en": "Other Corridor" }), "information", LEVEL_1F, (30.0, -1.5), 21);
    disc_poi["salience"] = json!(1.0);

    let pkg_blocked = open(&station(&g, vec![detour_poi.clone(), disc_poi]));
    let guided_blocked = guide(&pkg_blocked, 1, 3, Profile::Fastest);
    let turn_idx = guided_blocked.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(select(&pkg_blocked, &LandmarkIndex::build(&pkg_blocked), &guided_blocked)[turn_idx], None);

    // Opening a direct 1.5 m passage between node 2 and node 11 makes the same POI genuinely visible.
    g.edge(2, 11, json!({}));
    let pkg_open = open(&station(&g, vec![detour_poi]));
    let guided_open = guide(&pkg_open, 1, 3, Profile::Fastest);
    let turn_idx = guided_open.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(
        select(&pkg_open, &LandmarkIndex::build(&pkg_open), &guided_open)[turn_idx].as_ref().map(|l| l.id.as_str()),
        Some("poi-thin-detour")
    );
}

#[test]
fn unobstructed_mid_leg_poi_snapped_to_hop_endpoint_on_long_edge_is_selected() {
    // Unsubdivided 40 m straight corridor edge 1 (0, 0) -> 2 (40, 0), plus a disconnected
    // parallel corridor behind a wall at y = 2.5.
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 40.0, 0.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.node(10, 0.0, 2.5, LEVEL_1F, "walk");
    g.node(11, 40.0, 2.5, LEVEL_1F, "walk");
    g.edge(10, 11, json!({}));

    // Unobstructed mid-leg POI at (20.5, 2.5) snapped to endpoint node 1 with poi.edge == None.
    // Nearest route node to viewer_xy (20.5, 0.0) is node 2 (19.5 m away > max_walk 11.5 m),
    // yet node 1 is an endpoint of the viewer's current non-gate hop_edge, so it MUST be selected.
    let mid_shop = g.poi("poi-mid-shop", json!({ "ja": "売店", "en": "Mid Kiosk" }), "shop", LEVEL_1F, (20.5, 2.5), 1);
    let pkg = open(&station(&g, vec![mid_shop.clone()]));
    let loaded = pkg.pois().get(pkg.pois().index_of("poi-mid-shop").unwrap());
    assert_eq!(loaded.edge, None, "test POI must have poi.edge == None");
    let guided = guide(&pkg, 1, 2, Profile::Fastest);
    let cont_idx = guided.steps.iter().position(|s| s.maneuver == Maneuver::Continue).expect("continue step");
    assert_eq!(
        select(&pkg, &LandmarkIndex::build(&pkg), &guided)[cont_idx].as_ref().map(|l| l.id.as_str()),
        Some("poi-mid-shop")
    );

    // Back-facing frontage on the same endpoint-snapped POI is still rejected by Check 2.
    let mut back_facing = mid_shop;
    let (bf_lon, bf_lat) = g.geo.lon_lat(20.5, 4.5);
    back_facing["frontage"] = json!([bf_lon, bf_lat]);
    let pkg_back = open(&station(&g, vec![back_facing]));
    let guided_back = guide(&pkg_back, 1, 2, Profile::Fastest);
    let cont_back = guided_back.steps.iter().position(|s| s.maneuver == Maneuver::Continue).expect("continue step");
    assert_eq!(select(&pkg_back, &LandmarkIndex::build(&pkg_back), &guided_back)[cont_back], None);

    // A POI at the exact same coordinates snapped to a disconnected parallel corridor is still rejected.
    let behind_wall = g.poi("poi-mid-behind", json!({ "ja": "壁裏売店", "en": "Hidden Shop" }), "shop", LEVEL_1F, (20.5, 2.5), 10);
    let pkg_wall = open(&station(&g, vec![behind_wall]));
    let guided_wall = guide(&pkg_wall, 1, 2, Profile::Fastest);
    let cont_wall = guided_wall.steps.iter().position(|s| s.maneuver == Maneuver::Continue).expect("continue step");
    assert_eq!(select(&pkg_wall, &LandmarkIndex::build(&pkg_wall), &guided_wall)[cont_wall], None);
}

#[test]
fn gate_poi_on_opposite_side_of_fare_gate_is_visible_while_non_gate_poi_is_rejected() {
    // Route stays in unpaid concourse (1 -> 2 -> 3). A fare gate edge (2 -> 10) opens
    // into paid zone `zone-a` (`10 -> 11`).
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 30.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 30.0, 30.0, LEVEL_1F, "walk");
    g.node(10, 30.0, -2.5, LEVEL_1F, "gate");
    g.node(11, 30.0, -5.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(2, 10, json!({ "fare_gate": true, "asset_id": "gate-east" }));
    g.edge(10, 11, json!({ "fare_zone_id": "zone-a" }));

    // 1. PoiCategory::Gate snapped on the opposite side of its gate edge (node 10, paid zone-a)
    //    IS accepted as a visible turn landmark when reachable across that gate edge within max_walk.
    let gate_poi = g.poi("poi-east-gate", json!({ "ja": "東改札", "en": "East Gate" }), "gate", LEVEL_1F, (30.0, -2.5), 10);
    let pkg_gate = open(&station(&g, vec![gate_poi]));
    let node_2 = pkg_gate.graph().node_index(2).unwrap();
    let loaded_gate = pkg_gate.pois().get(pkg_gate.pois().index_of("poi-east-gate").unwrap());
    assert_ne!(loaded_gate.zone, pkg_gate.graph().node_zone(node_2), "gate POI must be in the opposite fare zone");
    let guided_gate = guide(&pkg_gate, 1, 3, Profile::Fastest);
    let turn_idx = guided_gate.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(
        select(&pkg_gate, &LandmarkIndex::build(&pkg_gate), &guided_gate)[turn_idx].as_ref().map(|l| l.id.as_str()),
        Some("poi-east-gate")
    );

    // 2. Non-gate POIs (Shop & Restroom) on the opposite side of that same gate edge (node 10)
    //    are REJECTED.
    let mut paid_shop = g.poi("poi-paid-shop", json!({ "ja": "改札内売店", "en": "Paid Shop" }), "shop", LEVEL_1F, (30.0, -2.5), 10);
    paid_shop["salience"] = json!(1.0);
    let mut paid_wc = g.poi("poi-paid-wc", json!({ "ja": "改札内トイレ", "en": "Paid Restroom" }), "restroom", LEVEL_1F, (30.0, -2.5), 10);
    paid_wc["salience"] = json!(1.0);
    let pkg_non_gate = open(&station(&g, vec![paid_shop, paid_wc]));
    let guided_non_gate = guide(&pkg_non_gate, 1, 3, Profile::Fastest);
    let turn_non_gate = guided_non_gate.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(select(&pkg_non_gate, &LandmarkIndex::build(&pkg_non_gate), &guided_non_gate)[turn_non_gate], None);

    // 3. Check 3 must NOT expand past the gate edge into the opposite zone: a Gate POI snapped
    //    further inside the paid zone (node 11, past edge 10 -> 11) is REJECTED.
    let deep_gate = g.poi("poi-deep-gate", json!({ "ja": "奥改札", "en": "Far Gate" }), "gate", LEVEL_1F, (30.0, -3.5), 11);
    let pkg_deep = open(&station(&g, vec![deep_gate]));
    let guided_deep = guide(&pkg_deep, 1, 3, Profile::Fastest);
    let turn_deep = guided_deep.steps.iter().position(|s| s.maneuver == Maneuver::TurnLeft).expect("left turn");
    assert_eq!(select(&pkg_deep, &LandmarkIndex::build(&pkg_deep), &guided_deep)[turn_deep], None);
}
