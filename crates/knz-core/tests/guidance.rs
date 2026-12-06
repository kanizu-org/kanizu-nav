//! Guidance: maneuver compression, bilingual instructions, floor-change and
//! asset metadata, and off-route tracking. All inputs are synthetic.

mod common;

use common::{demo, expect_route, fresh_session, node, open, request};
use knz_core::guidance::tracker::{Observation, RouteTracker, TrackState, TrackerConfig};
use knz_core::guidance::{GateDirection, GuidedRoute, Labels, Maneuver, VerticalDirection};
use knz_core::package::manifest::L10n;
use knz_core::package::LoadedPackage;
use knz_core::routing::graph::ConnectorKind;
use knz_core::routing::{Profile, RouteRequest};
use knz_core::testkit::{demo_station, DemoOptions, GraphAuthor, LEVEL_1F, LEVEL_2F, NOW_MS};
use serde_json::json;

fn guide(pkg: &std::sync::Arc<LoadedPackage>, req: &RouteRequest, labels: &Labels) -> GuidedRoute {
    let mut session = fresh_session(pkg);
    let route = expect_route(session.route(req, NOW_MS).unwrap());
    session.guide(&route, labels)
}

fn maneuvers(guided: &GuidedRoute) -> Vec<Maneuver> {
    guided.steps.iter().map(|s| s.maneuver).collect()
}

fn text(guided: &GuidedRoute) -> Vec<(&str, &str)> {
    guided.steps.iter().map(|s| (s.instruction.ja.as_str(), s.instruction.en.as_str())).collect()
}

#[test]
fn step_free_trip_to_a_platform_reads_as_a_handful_of_decisions() {
    let pkg = demo();
    let labels = Labels { origin: L10n::new("西口", "the West Entrance"), destination: L10n::new("1番線ホーム", "Platform 1") };
    let guided = guide(&pkg, &request(&pkg, 100, 241, Profile::StepFree), &labels);

    // Nine hops become eight cards.
    assert_eq!(
        maneuvers(&guided),
        [
            Maneuver::Start,
            Maneuver::Continue,
            Maneuver::TurnLeft,
            Maneuver::TakeElevator,
            // The cab is a through cab (`exit: rear`): the traveller steps out
            // facing north and the corridor to the gate runs south.
            Maneuver::UTurn,
            Maneuver::PassTicketGate,
            Maneuver::Continue,
            Maneuver::Arrive,
        ]
    );
    assert_eq!(
        text(&guided),
        [
            ("西口から出発", "Start from the West Entrance"),
            ("エレベーター方面へ40m進む", "Walk 40 m toward the elevator"),
            ("左に曲がり、エレベーターまで25m進む", "Turn left and walk 25 m to the elevator"),
            ("エレベーターで2Fへ上がる", "Take the elevator up to 2F"),
            ("Uターンして、中央改札まで25m進む", "Make a U-turn and walk 25 m to the Central Gate"),
            ("中央改札を通る", "Pass through the Central Gate"),
            ("そのまま1番線ホームまで12m進む", "Continue 12 m to Platform 1"),
            ("1番線ホームに到着", "Arrive at Platform 1"),
        ]
    );

    let elevator = &guided.steps[3];
    let change = elevator.floor_change.as_ref().expect("floor change");
    assert_eq!((change.from_level_id.as_str(), change.to_level_id.as_str()), ("level-1f", "level-2f"));
    assert_eq!((change.from_short_name.as_str(), change.to_short_name.as_str(), change.direction), ("1F", "2F", VerticalDirection::Up));
    assert_eq!(elevator.asset_id.as_deref(), Some("ev-a"), "the card links to the asset a one-tap detour blocks");
    assert_eq!((elevator.from_node, elevator.from_node_id, elevator.level_id.as_str()), (node(&pkg, 110), 110, "level-1f"));
    assert_eq!(elevator.detail.as_ref().map(|d| d.ja.as_str()), Some("1F → 2F"));
    assert!(elevator.step_free);
    assert!((elevator.duration_s - (5.0 / 1.0 + 30.0)).abs() < 1e-3, "ride plus waiting overhead: {}", elevator.duration_s);

    let turn = &guided.steps[2];
    assert!((turn.turn_deg.unwrap() - 90.0).abs() < 1.0);
    assert_eq!(turn.from_node_id, 102);
    assert!(guided.steps[1].turn_deg.is_none());

    let gate = &guided.steps[5];
    assert_eq!(gate.asset_id.as_deref(), Some("gate-central"));
    assert_eq!(gate.gate_direction, Some(GateDirection::Enter));
    assert_eq!(gate.detail.as_ref().map(|d| d.en.as_str()), Some("Enter the paid area"));
    assert!(!gate.ic_only);
    assert!(guided.steps.iter().filter(|s| s.asset_id.is_some()).count() == 2);

    // Distances and times tile the route exactly.
    let total_m: f64 = guided.steps.iter().map(|s| s.distance_m).sum();
    let total_s: f64 = guided.steps.iter().map(|s| s.duration_s).sum();
    assert!((total_m - 115.0).abs() < 0.05 && (guided.summary.distance_m - 115.0).abs() < 0.05, "{total_m}");
    assert!((total_s - guided.summary.duration_s).abs() < 1e-3);
    assert!(guided.steps.windows(2).all(|w| w[0].cumulative_m <= w[1].cumulative_m));
    assert!((guided.steps.last().unwrap().cumulative_m - total_m).abs() < 1e-6);
    for pair in guided.steps[1..guided.steps.len() - 1].windows(2) {
        assert_eq!(pair[0].point_range.1, pair[1].point_range.0, "steps cover the polyline without gaps");
    }

    assert_eq!(guided.points.len(), 10);
    assert_eq!(guided.cumulative_m.len(), guided.points.len());
    assert_eq!(guided.destination, node(&pkg, 241));
    assert_eq!(guided.summary.level_ids, ["level-1f", "level-2f"]);
    assert_eq!(guided.summary.gates, 1);
    assert!(guided.summary.step_free);
    let [ride] = &guided.summary.connectors[..] else { panic!("one connector") };
    assert_eq!((ride.kind, ride.asset_id.as_deref(), ride.to_level_id.as_str()), (ConnectorKind::Elevator, Some("ev-a"), "level-2f"));
}

#[test]
fn stairs_escalators_and_exits() {
    let pkg = demo();
    let labels = Labels::default();

    // Stairs up, doubling back at the top.
    let up = guide(&pkg, &request(&pkg, 100, 201, Profile::Shortest), &labels);
    assert_eq!(maneuvers(&up), [Maneuver::Start, Maneuver::Continue, Maneuver::TakeStairs, Maneuver::UTurn, Maneuver::Arrive]);
    assert_eq!(text(&up)[1], ("階段まで25m進む", "Walk 25 m to the stairs"));
    assert_eq!(text(&up)[2], ("階段で2Fへ上がる", "Take the stairs up to 2F"));
    assert_eq!(text(&up)[3], ("Uターンして、目的地まで15m進む", "Make a U-turn and walk 15 m to your destination"));
    assert_eq!(text(&up)[4], ("目的地に到着", "Arrive at your destination"));
    let stairs = &up.steps[2];
    assert!(!stairs.step_free && !up.summary.step_free);
    assert_eq!(stairs.asset_id.as_deref(), Some("stairs-north"));
    assert!(stairs.detail.is_none());
    // The mid-landing is part of the drawn line and of the walked distance.
    assert_eq!(stairs.point_range.1 - stairs.point_range.0, 2);
    assert!((stairs.distance_m - 2.0 * 31.25f64.sqrt()).abs() < 0.01);
    assert!((up.points[stairs.point_range.0 as usize + 1].xyz[2] - 2.5).abs() < 0.01);

    // The same stairs walked down traverse the landing in reverse.
    let down = guide(&pkg, &request(&pkg, 201, 100, Profile::Shortest), &labels);
    let stairs = down.steps.iter().find(|s| s.maneuver == Maneuver::TakeStairs).unwrap();
    assert_eq!(stairs.instruction.en, "Take the stairs down to 1F");
    assert_eq!(stairs.floor_change.as_ref().unwrap().direction, VerticalDirection::Down);
    let z: Vec<f32> = (stairs.point_range.0..=stairs.point_range.1).map(|i| down.points[i as usize].xyz[2]).collect();
    assert_eq!(z, [5.0, 2.5, 0.0]);

    let escalator = guide(&pkg, &request(&pkg, 103, 230, Profile::Shortest), &labels);
    assert_eq!(maneuvers(&escalator), [Maneuver::Start, Maneuver::Continue, Maneuver::TakeEscalator, Maneuver::Arrive]);
    assert_eq!(text(&escalator)[2], ("エスカレーターで2Fへ上がる", "Take the escalator up to 2F"));

    // Leaving the paid area, then two floors down in one ride.
    let out = guide(&pkg, &request(&pkg, 241, 305, Profile::StepFree), &labels);
    let gate = out.steps.iter().find(|s| s.maneuver == Maneuver::PassTicketGate).unwrap();
    assert_eq!(gate.gate_direction, Some(GateDirection::Exit));
    assert_eq!(gate.detail.as_ref().map(|d| d.ja.as_str()), Some("改札外へ出場"));
    let ride = out.steps.iter().find(|s| s.maneuver == Maneuver::TakeElevator).unwrap();
    assert_eq!(ride.instruction.ja, "エレベーターでB1Fへ下りる");
    assert_eq!(ride.detail.as_ref().map(|d| d.en.as_str()), Some("2F → B1F"));
    assert_eq!(out.summary.level_ids, ["level-2f", "level-b1f"]);

    // Outdoor legs are flagged.
    let plaza = guide(&pkg, &request(&pkg, 100, 108, Profile::Shortest), &labels);
    assert!(plaza.steps[1].outdoor);
    assert_eq!(plaza.steps[1].detail.as_ref().map(|d| d.en.as_str()), Some("Outdoors"));
    assert!((plaza.summary.outdoor_m - 3200f64.sqrt()).abs() < 0.05);

    // Crossing between buildings on one storey is not a floor change.
    let annex = guide(&pkg, &request(&pkg, 103, 151, Profile::Shortest), &labels);
    assert_eq!(maneuvers(&annex), [Maneuver::Start, Maneuver::Continue, Maneuver::Arrive]);
    assert!(annex.steps.iter().all(|s| s.floor_change.is_none()));
    assert_eq!(annex.summary.level_ids, ["level-1f", "level-1f-annex"]);

    // Right turn: east along the concourse, then south to the bus stop.
    let bus = guide(&pkg, &RouteRequest { prefer_indoor: true, ..request(&pkg, 100, 108, Profile::Shortest) }, &labels);
    assert_eq!(maneuvers(&bus), [Maneuver::Start, Maneuver::Continue, Maneuver::TurnRight, Maneuver::Arrive]);
    assert!((bus.steps[2].turn_deg.unwrap() + 90.0).abs() < 1.0);
}

#[test]
fn zero_length_route_is_start_and_arrive() {
    let pkg = demo();
    let guided = guide(&pkg, &request(&pkg, 102, 102, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&guided), [Maneuver::Start, Maneuver::Arrive]);
    assert_eq!(guided.points.len(), 1);
    assert_eq!(guided.summary.distance_m, 0.0);
}

/// A single corridor built to hit every remaining maneuver.
fn winding_corridor() -> std::sync::Arc<LoadedPackage> {
    let mut g = GraphAuthor::new();
    let diagonal = 30.0 * std::f64::consts::FRAC_1_SQRT_2;
    for (id, x, y, level) in [
        (1, 0.0, 0.0, LEVEL_1F),
        (2, 30.0, 0.0, LEVEL_1F),
        (3, 30.0 + diagonal, diagonal, LEVEL_1F),
        (4, 60.0 + diagonal, diagonal, LEVEL_1F),
        (5, 30.0 + diagonal, diagonal + 2.8, LEVEL_1F),
        (6, 20.0 + diagonal, diagonal + 2.8, LEVEL_1F),
        (7, diagonal - 10.0, diagonal + 2.8, LEVEL_1F),
        (8, diagonal - 20.0, diagonal + 2.8, LEVEL_2F),
        (9, diagonal - 30.0, diagonal + 2.8, LEVEL_1F),
    ] {
        g.node(id, x, y, level, "walk");
    }
    for (a, b) in [(1, 2), (2, 3), (3, 4), (4, 5)] {
        g.edge(a, b, json!({}));
    }
    g.edge(5, 6, json!({ "connector": "ramp", "asset_id": "ramp-flat" }));
    g.edge(6, 7, json!({ "connector": "moving_walkway", "asset_id": "walkway-1", "one_way": true }));
    g.edge(7, 8, json!({ "connector": "ramp", "asset_id": "ramp-up" }));
    g.edge(8, 9, json!({}));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    open(&fixture)
}

#[test]
fn slight_turns_u_turns_ramps_and_walkways() {
    let pkg = winding_corridor();
    let guided = guide(&pkg, &request(&pkg, 1, 9, Profile::StepFree), &Labels::default());
    assert_eq!(
        maneuvers(&guided),
        [
            Maneuver::Start,
            Maneuver::Continue,
            Maneuver::SlightLeft,
            Maneuver::SlightRight,
            Maneuver::UTurn,
            Maneuver::TakeRamp,
            Maneuver::TakeMovingWalkway,
            Maneuver::TakeRamp,
            Maneuver::Continue,
            Maneuver::Arrive,
        ]
    );
    let lines = text(&guided);
    assert_eq!(lines[1], ("スロープ方面へ30m進む", "Walk 30 m toward the ramp"));
    assert_eq!(lines[2], ("斜め左に進み、スロープ方面へ30m進む", "Bear left and walk 30 m toward the ramp"));
    assert_eq!(lines[3], ("斜め右に進み、スロープ方面へ30m進む", "Bear right and walk 30 m toward the ramp"));
    assert_eq!(lines[4], ("Uターンして、スロープまで30m進む", "Make a U-turn and walk 30 m to the ramp"));
    assert_eq!(lines[5], ("スロープを進む", "Take the ramp"));
    assert_eq!(lines[6], ("動く歩道に乗る", "Ride the moving walkway"));
    assert_eq!(lines[7], ("スロープで2Fへ上がる", "Take the ramp up to 2F"));
    assert_eq!(lines[8], ("そのまま1Fへ進む", "Continue through to 1F"));

    let turns: Vec<Option<i32>> = guided.steps[1..5].iter().map(|s| s.turn_deg.map(|d| d.round() as i32)).collect();
    assert_eq!(turns, [None, Some(45), Some(-45), Some(175)]);
    assert_eq!(guided.steps[5].detail.as_ref().map(|d| d.en.as_str()), Some("Stays on this floor"));
    assert!(guided.steps[5].floor_change.is_none());
    assert_eq!(guided.steps[6].asset_id.as_deref(), Some("walkway-1"));
    assert_eq!(guided.steps[7].floor_change.as_ref().unwrap().direction, VerticalDirection::Up);
    // A storey change over a plain walked edge is still announced.
    assert_eq!(guided.steps[8].floor_change.as_ref().unwrap().direction, VerticalDirection::Down);
    // Only connectors that change floors are summarised as such.
    assert_eq!(guided.summary.connectors.len(), 1);

    // The walkway is one-way: there is no route back along it.
    let mut session = fresh_session(&pkg);
    assert!(session.route(&request(&pkg, 9, 1, Profile::Shortest), NOW_MS).unwrap().route().is_none());
}

#[test]
fn guidance_serialises_for_the_platform_layers() {
    let pkg = demo();
    let guided = guide(&pkg, &request(&pkg, 100, 241, Profile::StepFree), &Labels::default());
    let wire = serde_json::to_value(&guided).unwrap();
    assert_eq!(wire["steps"][3]["maneuver"], "take_elevator");
    assert_eq!(wire["steps"][3]["asset_id"], "ev-a");
    assert_eq!(wire["steps"][3]["floor_change"]["direction"], "up");
    assert_eq!(wire["steps"][5]["maneuver"], "pass_ticket_gate");
    assert_eq!(wire["steps"][5]["gate_direction"], "enter");
    assert_eq!(wire["steps"][2]["instruction"]["ja"], "左に曲がり、エレベーターまで25m進む");
    assert_eq!(wire["fence"]["package_generation"], json!(pkg.generation()));
    assert_eq!(wire["points"].as_array().unwrap().len(), 10);
    assert!(wire["points"][0]["lon_lat"][0].as_f64().unwrap() > 9.9);
}

// ------------------------------------------------------------ tracking

fn fix(x: f32, y: f32, level: Option<u16>) -> Observation {
    Observation { x, y, level, accuracy_m: None }
}

#[test]
fn tracker_follows_progress_and_recommends_reroute_only_after_sustained_drift() {
    let pkg = demo();
    let levels = pkg.levels();
    let (b1, f1, f2) = (levels.index_of("level-b1f"), levels.index_of("level-1f"), levels.index_of("level-2f"));
    let guided = guide(&pkg, &request(&pkg, 100, 241, Profile::StepFree), &Labels::default());
    let mut tracker = RouteTracker::new(TrackerConfig::default());

    let p = tracker.update(&guided, levels, fix(10.0, 1.0, f1));
    assert_eq!(p.state, TrackState::OnRoute);
    assert!((p.progress_m - 10.0).abs() < 0.01 && (p.distance_from_route_m - 1.0).abs() < 0.01);
    assert_eq!(p.step_index, 1);
    assert!((p.remaining_m - 105.0).abs() < 0.05);
    assert!(p.remaining_s > 0.0 && p.remaining_s < guided.summary.duration_s);
    assert!(p.matched_xyz.iter().zip([10.0, 0.0, 0.0]).all(|(got, want)| (got - want).abs() < 1e-3), "{:?}", p.matched_xyz);

    let p = tracker.update(&guided, levels, fix(41.0, 12.0, f1));
    assert_eq!((p.state, p.step_index), (TrackState::OnRoute, 2));
    assert!((p.progress_m - 52.0).abs() < 0.01);

    // One wild fix is ridden out; three in a row are not.
    let p = tracker.update(&guided, levels, fix(10.0, 30.0, f1));
    assert_eq!(p.state, TrackState::Drifting);
    assert!(!p.reroute_recommended && (p.progress_m - 52.0).abs() < 0.01, "progress holds while drifting");
    let p = tracker.update(&guided, levels, fix(40.5, 14.0, f1));
    assert_eq!(p.state, TrackState::OnRoute);
    for expected in [TrackState::Drifting, TrackState::Drifting, TrackState::OffRoute, TrackState::OffRoute] {
        let p = tracker.update(&guided, levels, fix(10.0, 30.0, f1));
        assert_eq!(p.state, expected);
        assert_eq!(p.reroute_recommended, expected == TrackState::OffRoute);
        assert!(p.distance_from_route_m > 25.0);
    }
    // A fix that honest about its own uncertainty is not evidence of leaving the route.
    let vague = Observation { accuracy_m: Some(25.0), ..fix(10.0, 30.0, f1) };
    assert_eq!(tracker.update(&guided, levels, vague).state, TrackState::OnRoute);

    // Right place, wrong storey.
    let p = tracker.update(&guided, levels, fix(40.0, 20.0, b1));
    assert!(p.wrong_floor && p.state == TrackState::Drifting);

    // Upstairs. Without a level the fix could be either storey; progress breaks the tie.
    tracker.reset();
    let p = tracker.update(&guided, levels, fix(40.0, 10.0, f2));
    assert_eq!(p.state, TrackState::OnRoute);
    assert!((p.progress_m - 85.0).abs() < 0.01);
    assert_eq!(guided.steps[p.step_index].maneuver, Maneuver::UTurn, "out of the through cab's rear door, then back south");
    let p = tracker.update(&guided, levels, fix(40.0, 6.0, None));
    assert!((p.progress_m - 89.0).abs() < 0.01, "a level-less fix must not snap back to the 1F pass under it: {}", p.progress_m);

    let p = tracker.update(&guided, levels, fix(40.0, -18.5, f2));
    assert_eq!(p.state, TrackState::Arrived);
    assert!(p.remaining_m < 2.0);
    assert_eq!(guided.steps[p.step_index].maneuver, Maneuver::Continue);
}

/// A walk to an elevator, a 6 m ride straight up, and a walk on from the
/// upper stop; beside it, stairs whose upper corridor doubles back over
/// their foot.
fn vertical_ride() -> std::sync::Arc<LoadedPackage> {
    const UP: (&str, f64) = (LEVEL_2F.0, 6.0);
    let mut g = GraphAuthor::new();
    for (id, x, y, level, kind) in [
        (1, 0.0, 0.0, LEVEL_1F, "walk"),
        (2, 20.0, 0.0, LEVEL_1F, "elevator"),
        (3, 20.0, 0.0, UP, "elevator"),
        (4, 20.0, 15.0, UP, "walk"),
        (5, 40.0, -10.0, LEVEL_1F, "walk"),
        (6, 40.0, 0.0, LEVEL_1F, "walk"),
        (7, 50.0, 0.0, UP, "walk"),
        (8, 30.0, 0.0, UP, "walk"),
    ] {
        g.node(id, x, y, level, kind);
    }
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "connector": "elevator", "asset_id": "ev-x" }));
    g.edge(3, 4, json!({}));
    g.edge(5, 6, json!({}));
    g.edge(6, 7, json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-x" }));
    g.edge(7, 8, json!({}));

    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    open(&fixture)
}

#[test]
fn tracker_finishes_a_vertical_ride_on_the_observed_floor() {
    let pkg = vertical_ride();
    let levels = pkg.levels();
    let (f1, f2) = (levels.index_of("level-1f"), levels.index_of("level-2f"));
    let config = TrackerConfig::default();
    assert!(config.arrival_m < 6.0, "the ride is longer than the arrival radius");

    // The trip ends at the upper elevator stop.
    let guided = guide(&pkg, &request(&pkg, 1, 3, Profile::StepFree), &Labels::default());
    assert!((guided.summary.distance_m - 26.0).abs() < 0.01);
    let mut tracker = RouteTracker::new(config);
    let p = tracker.update(&guided, levels, fix(20.0, 0.0, f1));
    assert_eq!(p.state, TrackState::OnRoute, "at the foot of the shaft the ride is still ahead");
    assert!((p.progress_m - 20.0).abs() < 0.01 && (p.remaining_m - 6.0).abs() < 0.01);
    let p = tracker.update(&guided, levels, fix(20.0, 0.0, None));
    assert!((p.progress_m - 20.0).abs() < 0.01, "a level-less fix does not claim the ride");
    let p = tracker.update(&guided, levels, fix(20.0, 0.0, f2));
    assert_eq!(p.state, TrackState::Arrived);
    assert!((p.progress_m - 26.0).abs() < 0.01 && p.remaining_m < 0.01 && p.distance_from_route_m < 0.01);
    assert!((p.matched_xyz[2] - 6.0).abs() < 1e-3, "{:?}", p.matched_xyz);
    assert!(!p.wrong_floor);

    // The trip continues along the upper floor.
    let guided = guide(&pkg, &request(&pkg, 1, 4, Profile::StepFree), &Labels::default());
    let mut tracker = RouteTracker::new(config);
    let p = tracker.update(&guided, levels, fix(20.0, 0.0, f1));
    assert!((p.progress_m - 20.0).abs() < 0.01);
    assert_eq!(guided.steps[p.step_index].asset_id.as_deref(), Some("ev-x"));
    let p = tracker.update(&guided, levels, fix(20.0, 0.0, f2));
    assert_eq!(p.state, TrackState::OnRoute);
    assert!((p.progress_m - 26.0).abs() < 0.01, "stepping out upstairs completes the ride: {}", p.progress_m);
    assert!(guided.steps[p.step_index].asset_id.is_none() && guided.steps[p.step_index].maneuver != Maneuver::Arrive);
    let p = tracker.update(&guided, levels, fix(20.5, 7.0, f2));
    assert_eq!(p.state, TrackState::OnRoute);
    assert!((p.progress_m - 33.0).abs() < 0.01);
    assert_eq!(tracker.update(&guided, levels, fix(20.0, 14.0, f2)).state, TrackState::Arrived);

    // Upstairs, directly over the foot of the stairs: both passes are at
    // distance zero, and the storey decides between them.
    let guided = guide(&pkg, &request(&pkg, 5, 8, Profile::Fastest), &Labels::default());
    let stairs_m = 136f64.sqrt();
    let mut tracker = RouteTracker::new(config);
    let p = tracker.update(&guided, levels, fix(40.0, 0.0, f1));
    assert!((p.progress_m - 10.0).abs() < 0.01);
    let p = tracker.update(&guided, levels, fix(40.0, 0.0, f2));
    assert_eq!(p.state, TrackState::OnRoute);
    assert!((p.progress_m - (20.0 + stairs_m)).abs() < 0.01, "{}", p.progress_m);
    assert!((p.matched_xyz[2] - 6.0).abs() < 1e-3);
}

#[test]
fn off_route_fix_snaps_to_a_node_and_replans() {
    let pkg = demo();
    let levels = pkg.levels();
    let f1 = levels.index_of("level-1f").unwrap();
    let mut session = fresh_session(&pkg);
    let req = request(&pkg, 100, 241, Profile::StepFree);
    let route = expect_route(session.route(&req, NOW_MS).unwrap());
    let guided = session.guide(&route, &Labels::default());
    let mut tracker = RouteTracker::new(TrackerConfig { off_route_fixes: 2, ..TrackerConfig::default() });

    // The traveller walked on east past the turn for elevator A.
    let mut last = None;
    for x in [62.0, 70.0, 78.0] {
        last = Some(tracker.update(&guided, levels, fix(x, 0.5, Some(f1))));
    }
    assert!(last.unwrap().reroute_recommended);

    let snap = pkg.snap_xy(78.0, 0.5, f1, knz_core::routing::spatial::LevelScope::Floor, 15.0).expect("snaps");
    assert_eq!(pkg.graph().node_id(snap.node), 104);
    let replanned = expect_route(session.route(&RouteRequest { from: snap.node, ..req }, NOW_MS).unwrap());
    assert_eq!(common::assets_used(&pkg, &replanned), ["ev-b", "gate-central"], "from here the other elevator is closer");
    tracker.reset();
    let guided = session.guide(&replanned, &Labels::default());
    assert_eq!(tracker.update(&guided, levels, fix(80.0, 0.0, Some(f1))).state, TrackState::OnRoute);
}
