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
            ("左に曲がり、エレベーターまで25m進む", "Turn left toward the elevator (25 m)"),
            ("エレベーターで2Fへ上がる", "Take the elevator up to 2F"),
            ("Uターンして、中央改札まで25m進む", "Make a U-turn toward the Central Gate (25 m)"),
            ("中央改札を通る", "Pass through the Central Gate"),
            ("そのまま1番線ホームまで12m進む", "Continue to Platform 1 (12 m)"),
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

    // Stairs up: 20 m east, 90° left into the 5 m stair vestibule (preserved below MIN_LEG_M = 7 m),
    // stairs up, doubling back at the top.
    let up = guide(&pkg, &request(&pkg, 100, 201, Profile::Shortest), &labels);
    assert_eq!(maneuvers(&up), [Maneuver::Start, Maneuver::Continue, Maneuver::TurnLeft, Maneuver::TakeStairs, Maneuver::UTurn, Maneuver::Arrive]);
    assert_eq!(text(&up)[1], ("階段方面へ20m進む", "Walk 20 m toward the stairs"));
    assert_eq!(text(&up)[2], ("左に曲がり、階段まで5m進む", "Turn left toward the stairs (5 m)"));
    assert_eq!(text(&up)[3], ("階段で2Fへ上がる", "Take the stairs up to 2F"));
    assert_eq!(text(&up)[4], ("Uターンして、目的地まで15m進む", "Make a U-turn and walk 15 m to your destination"));
    assert_eq!(text(&up)[5], ("目的地に到着", "Arrive at your destination"));
    let stairs = &up.steps[3];
    assert!(!stairs.step_free && !up.summary.step_free);
    assert_eq!(stairs.asset_id.as_deref(), Some("stairs-north"));
    assert_eq!(stairs.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("約30段", "~30 steps")));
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
        // Side branches at nodes 2 & 3 so the slight turns are genuine degree-3 junctions.
        (10, 45.0, 0.0, LEVEL_1F),
        (11, 30.0 + diagonal + 10.0, diagonal + 10.0, LEVEL_1F),
    ] {
        g.node(id, x, y, level, "walk");
    }
    for (a, b) in [(1, 2), (2, 3), (3, 4), (4, 5), (2, 10), (3, 11)] {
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
    assert_eq!(lines[4], ("Uターンして、スロープまで30m進む", "Make a U-turn toward the ramp (30 m)"));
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

#[test]
fn a_route_to_where_the_traveller_stands_arrives() {
    let pkg = demo();
    let levels = pkg.levels();
    let (f1, f2) = (levels.index_of("level-1f"), levels.index_of("level-2f"));
    let guided = guide(&pkg, &request(&pkg, 102, 102, Profile::Fastest), &Labels::default());
    let [x, y, _] = guided.points[0].xyz;
    let mut tracker = RouteTracker::new(TrackerConfig::default());

    for level in [f1, None] {
        let p = tracker.update(&guided, levels, fix(x + 3.0, y, level));
        assert_eq!((p.state, p.wrong_floor, p.reroute_recommended), (TrackState::Arrived, false, false));
        assert_eq!((p.progress_m, p.remaining_m, p.remaining_s), (0.0, 0.0, 0.0));
        assert!((p.distance_from_route_m - 3.0).abs() < 1e-3);
        assert_eq!(p.matched_xyz, guided.points[0].xyz);
    }

    // 50 m away it drifts, then leaves the route.
    for expected in [TrackState::Drifting, TrackState::Drifting, TrackState::OffRoute] {
        let p = tracker.update(&guided, levels, fix(x + 50.0, y, f1));
        assert_eq!((p.state, p.wrong_floor, p.reroute_recommended), (expected, false, expected == TrackState::OffRoute));
        assert!((p.distance_from_route_m - 50.0).abs() < 1e-3);
    }
    // Unless the fix may be that far out itself.
    let vague = Observation { accuracy_m: Some(40.0), ..fix(x + 50.0, y, f1) };
    assert_eq!(tracker.update(&guided, levels, vague).state, TrackState::Arrived);

    // Right place, wrong storey.
    let p = tracker.update(&guided, levels, fix(x, y, f2));
    assert_eq!((p.state, p.wrong_floor), (TrackState::Drifting, true));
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

fn graph_pkg(g: &GraphAuthor) -> std::sync::Arc<LoadedPackage> {
    let mut fixture = demo_station(&DemoOptions::v1_1());
    fixture.graph = g.graph("1.1");
    fixture.pois = json!({ "pois": [] });
    fixture.manifest.as_object_mut().unwrap().remove("portals");
    open(&fixture)
}

#[test]
fn transfer_gate_between_paid_zones_classifies_named_unnamed_ic_only_and_double_hop() {
    let mut g = GraphAuthor::new();
    // 1 --(zone-a)--> 2 ==(named transfer gate)==> 3 --(zone-b)--> 4
    // 4 ==(unnamed transfer gate, ic_only)==> 5 --(zone-c)--> 6
    // 6 ==(double-hop gate: 6->7->8)==> 8 --(zone-d)--> 9
    for (id, x, kind) in [
        (1, 0.0, "walk"),
        (2, 15.0, "gate"),
        (3, 17.0, "gate"),
        (4, 32.0, "gate"),
        (5, 34.0, "gate"),
        (6, 50.0, "gate"),
        (7, 51.0, "gate"),
        (8, 52.0, "gate"),
        (9, 68.0, "walk"),
    ] {
        g.node(id, x, 0.0, LEVEL_1F, kind);
    }
    g.edge(1, 2, json!({ "fare_zone_id": "zone-a" }));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-xfer-named", "name": { "ja": "連絡改札", "en": "Link Gate" } }));
    g.edge(3, 4, json!({ "fare_zone_id": "zone-b" }));
    g.edge(4, 5, json!({ "fare_gate": true, "asset_id": "gate-xfer-ic", "ic_only": true }));
    g.edge(5, 6, json!({ "fare_zone_id": "zone-c" }));
    g.edge(6, 7, json!({ "fare_gate": true, "asset_id": "gate-xfer-dbl-1" }));
    g.edge(7, 8, json!({ "fare_gate": true, "asset_id": "gate-xfer-dbl-2" }));
    g.edge(8, 9, json!({ "fare_zone_id": "zone-d" }));

    let pkg = graph_pkg(&g);

    // 1. Named transfer gate (zone-a -> zone-b)
    let named = guide(&pkg, &request(&pkg, 1, 4, Profile::Fastest), &Labels::default());
    let g1 = named.steps.iter().find(|s| s.maneuver == Maneuver::PassTicketGate).expect("named transfer gate");
    assert_eq!(g1.gate_direction, Some(GateDirection::Transfer));
    assert!(!g1.ic_only);
    assert_eq!((g1.instruction.ja.as_str(), g1.instruction.en.as_str()), ("連絡改札を通る", "Pass through Link Gate"));
    assert_eq!(g1.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("路線間の乗り換え改札", "Transfer gate between lines")));
    let wire = serde_json::to_value(&named).unwrap();
    let wire_gate = wire["steps"].as_array().unwrap().iter().find(|s| s["maneuver"] == "pass_ticket_gate").unwrap();
    assert_eq!(wire_gate["gate_direction"], "transfer");

    // 2. Unnamed IC-only transfer gate (zone-b -> zone-c)
    let unnamed = guide(&pkg, &request(&pkg, 3, 6, Profile::Fastest), &Labels::default());
    let g2 = unnamed.steps.iter().find(|s| s.maneuver == Maneuver::PassTicketGate).expect("unnamed transfer gate");
    assert_eq!(g2.gate_direction, Some(GateDirection::Transfer));
    assert!(g2.ic_only);
    assert_eq!((g2.instruction.ja.as_str(), g2.instruction.en.as_str()), ("乗り換え改札を通る", "Pass through the transfer gate"));
    assert_eq!(g2.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("ICカード専用・乗り換え改札", "IC-card-only transfer gate")));
    // Preceding walk also names the unnamed transfer gate cleanly.
    assert_eq!(
        (unnamed.steps[1].instruction.ja.as_str(), unnamed.steps[1].instruction.en.as_str()),
        ("乗り換え改札まで15m進む", "Head toward the transfer gate (15 m)")
    );

    // 3. Consecutive double-hop transfer gate (zone-c -> zone-d) classifies both hops as Transfer
    let dbl = guide(&pkg, &request(&pkg, 5, 9, Profile::Fastest), &Labels::default());
    let dbl_gates: Vec<_> = dbl.steps.iter().filter(|s| s.maneuver == Maneuver::PassTicketGate).collect();
    assert_eq!(dbl_gates.len(), 2);
    assert!(dbl_gates.iter().all(|s| s.gate_direction == Some(GateDirection::Transfer)));

    // 4. Boundary double-hop transfer gates: start-at (6->9), end-at (5->8), and standalone (6->8).
    // All three must classify BOTH hops as Transfer and never emit an out-of-gate transfer hint.
    for (from, to, label) in [(6, 9, "start-at"), (5, 8, "end-at"), (6, 8, "standalone")] {
        let route = guide(&pkg, &request(&pkg, from, to, Profile::Fastest), &Labels::default());
        let boundary_gates: Vec<_> = route.steps.iter().filter(|s| s.maneuver == Maneuver::PassTicketGate).collect();
        assert_eq!(boundary_gates.len(), 2, "{label}: expected 2 gate steps");
        for (idx, step) in boundary_gates.iter().enumerate() {
            assert_eq!(step.gate_direction, Some(GateDirection::Transfer), "{label} gate[{idx}]");
            assert_eq!(
                step.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())),
                Some(("路線間の乗り換え改札", "Transfer gate between lines")),
                "{label} gate[{idx}] detail must not be an out-of-gate exit hint"
            );
        }
    }
}

#[test]
fn out_of_gate_transfer_hints_only_for_distinct_paid_zones_across_unpaid_concourse() {
    let mut g = GraphAuthor::new();
    // 1 --(zone-a)--> 2 ==(exit gate A)==> 3 --(unpaid)--> 4 ==(enter gate B)==> 5 --(zone-b)--> 6
    // Also branch from 3 --(unpaid)--> 7 ==(enter gate A2)==> 8 --(zone-a)--> 9 (same-zone re-entry)
    // Also branch from 1 --(zone-a)--> 10 ==(ic_only exit gate)==> 11 --(unpaid)--> 4
    for (id, x, y, kind) in [
        (1, 0.0, 0.0, "walk"),
        (2, 15.0, 0.0, "gate"),
        (3, 17.0, 0.0, "gate"),
        (4, 35.0, 0.0, "gate"),
        (5, 37.0, 0.0, "gate"),
        (6, 55.0, 0.0, "walk"),
        (7, 17.0, 20.0, "gate"),
        (8, 17.0, 22.0, "gate"),
        (9, 17.0, 40.0, "walk"),
        (10, 15.0, -10.0, "gate"),
        (11, 17.0, -10.0, "gate"),
    ] {
        g.node(id, x, y, LEVEL_1F, kind);
    }
    g.edge(1, 2, json!({ "fare_zone_id": "zone-a" }));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-a-exit" }));
    g.edge(3, 4, json!({}));
    g.edge(4, 5, json!({ "fare_gate": true, "asset_id": "gate-b-enter" }));
    g.edge(5, 6, json!({ "fare_zone_id": "zone-b" }));
    g.edge(3, 7, json!({}));
    g.edge(7, 8, json!({ "fare_gate": true, "asset_id": "gate-a-reenter" }));
    g.edge(8, 9, json!({ "fare_zone_id": "zone-a" }));
    g.edge(1, 10, json!({ "fare_zone_id": "zone-a" }));
    g.edge(10, 11, json!({ "fare_gate": true, "asset_id": "gate-a-ic-exit", "ic_only": true }));
    g.edge(11, 4, json!({}));

    let pkg = graph_pkg(&g);

    // 1. Out-of-gate transfer (zone-a -> unpaid -> zone-b): Exit gate carries the hint; Enter gate stays normal.
    let xfer = guide(&pkg, &request(&pkg, 1, 6, Profile::Fastest), &Labels::default());
    let gates: Vec<_> = xfer.steps.iter().filter(|s| s.maneuver == Maneuver::PassTicketGate).collect();
    assert_eq!(gates.len(), 2);
    assert_eq!(gates[0].gate_direction, Some(GateDirection::Exit));
    assert_eq!(
        gates[0].detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())),
        Some(("改札外乗り換え（一度出場）", "Out-of-gate transfer (exit and re-enter)"))
    );
    assert_eq!(gates[1].gate_direction, Some(GateDirection::Enter));
    assert_eq!(gates[1].detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("改札内へ入場", "Enter the paid area")));

    // 2. IC-only Exit gate in an out-of-gate transfer combines both notices.
    let mut session = fresh_session(&pkg);
    session.block_asset("gate-a-exit").unwrap();
    let route = expect_route(session.route(&request(&pkg, 1, 6, Profile::Fastest), NOW_MS).unwrap());
    let ic_xfer = session.guide(&route, &Labels::default());
    let ic_exit = ic_xfer.steps.iter().find(|s| s.asset_id.as_deref() == Some("gate-a-ic-exit")).expect("ic exit gate");
    assert_eq!(ic_exit.gate_direction, Some(GateDirection::Exit));
    assert!(ic_exit.ic_only);
    assert_eq!(
        ic_exit.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())),
        Some(("ICカード専用・改札外乗り換え（一度出場）", "IC cards only · out-of-gate transfer (exit and re-enter)"))
    );

    // 3. Same-zone re-entry (zone-a -> unpaid -> zone-a): MUST NOT trigger out-of-gate transfer hint.
    let mut req_same = request(&pkg, 1, 9, Profile::Fastest);
    req_same.fare_policy = knz_core::routing::FarePolicy::Ignore;
    let same_zone = guide(&pkg, &req_same, &Labels::default());
    let same_exit = same_zone.steps.iter().find(|s| s.gate_direction == Some(GateDirection::Exit)).expect("exit gate");
    assert_eq!(same_exit.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("改札外へ出場", "Exit the paid area")));

    // 4. Normal terminal exit (zone-a -> unpaid, no subsequent Enter): MUST NOT trigger hint.
    let terminal = guide(&pkg, &request(&pkg, 1, 4, Profile::Fastest), &Labels::default());
    let term_exit = terminal.steps.iter().find(|s| s.gate_direction == Some(GateDirection::Exit)).expect("exit gate");
    assert_eq!(term_exit.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("改札外へ出場", "Exit the paid area")));
}

#[test]
fn double_hop_exit_gate_in_out_of_gate_transfer_hints_both_hops_consistently() {
    let mut g = GraphAuthor::new();
    // 1 --(zone-a)--> 2 ==(exit1)==> 3 ==(exit2)==> 4 --(unpaid)--> 5 ==(enter)==> 6 --(zone-b)--> 7
    for (id, x, kind) in [(1, 0.0, "walk"), (2, 15.0, "gate"), (3, 16.0, "gate"), (4, 17.0, "gate"), (5, 35.0, "gate"), (6, 37.0, "gate"), (7, 55.0, "walk")] {
        g.node(id, x, 0.0, LEVEL_1F, kind);
    }
    g.edge(1, 2, json!({ "fare_zone_id": "zone-a" }));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "exit-dbl-1" }));
    g.edge(3, 4, json!({ "fare_gate": true, "asset_id": "exit-dbl-2" }));
    g.edge(4, 5, json!({}));
    g.edge(5, 6, json!({ "fare_gate": true, "asset_id": "enter-b" }));
    g.edge(6, 7, json!({ "fare_zone_id": "zone-b" }));

    let pkg = graph_pkg(&g);
    let xfer = guide(&pkg, &request(&pkg, 1, 7, Profile::Fastest), &Labels::default());
    let gates: Vec<_> = xfer.steps.iter().filter(|s| s.maneuver == Maneuver::PassTicketGate).collect();
    assert_eq!(gates.len(), 3);
    for (idx, exit_step) in gates[..2].iter().enumerate() {
        assert_eq!(exit_step.gate_direction, Some(GateDirection::Exit), "exit[{idx}]");
        assert_eq!(
            exit_step.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())),
            Some(("改札外乗り換え（一度出場）", "Out-of-gate transfer (exit and re-enter)")),
            "both hops of a double-hop exit gate must consistently carry the out-of-gate transfer hint"
        );
    }
    assert_eq!(gates[2].gate_direction, Some(GateDirection::Enter));
    assert_eq!(gates[2].detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("改札内へ入場", "Enter the paid area")));
}

#[test]
fn post_gate_short_hop_lookahead_and_stair_riser_counts() {
    const LEVEL_MEZZ: (&str, f64) = ("level-2f", 3.3);
    let mut g = GraphAuthor::new();
    // Case A: Gate followed by 6 m walk (<= 10 m) into stairs (dz = 3.3 m -> 20 steps).
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 12.0, 0.0, LEVEL_1F, "gate");
    g.node(3, 14.0, 0.0, LEVEL_1F, "gate");
    g.node(4, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(5, 26.0, 0.0, LEVEL_MEZZ, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({ "fare_gate": true, "asset_id": "gate-short" }));
    g.edge(3, 4, json!({ "fare_zone_id": "zone-a" }));
    g.edge(4, 5, json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-20", "fare_zone_id": "zone-a" }));

    // Case B: Gate immediately followed by escalator (0 m walk) -> lookahead triggers.
    g.node(11, 0.0, 30.0, LEVEL_1F, "walk");
    g.node(12, 10.0, 30.0, LEVEL_1F, "gate");
    g.node(13, 12.0, 30.0, LEVEL_1F, "gate");
    g.node(14, 22.0, 30.0, LEVEL_MEZZ, "walk");
    g.edge(11, 12, json!({}));
    g.edge(12, 13, json!({ "fare_gate": true, "asset_id": "gate-zero" }));
    g.edge(13, 14, json!({ "connector": "escalator", "step_free": false, "asset_id": "esc-zero", "fare_zone_id": "zone-a" }));

    // Case C: Gate followed by 15 m walk (> 10 m) into stairs -> NO lookahead.
    g.node(21, 0.0, 60.0, LEVEL_1F, "walk");
    g.node(22, 10.0, 60.0, LEVEL_1F, "gate");
    g.node(23, 12.0, 60.0, LEVEL_1F, "gate");
    g.node(24, 27.0, 60.0, LEVEL_1F, "walk");
    g.node(25, 33.0, 60.0, LEVEL_MEZZ, "walk");
    g.edge(21, 22, json!({}));
    g.edge(22, 23, json!({ "fare_gate": true, "asset_id": "gate-long" }));
    g.edge(23, 24, json!({ "fare_zone_id": "zone-a" }));
    g.edge(24, 25, json!({ "connector": "stairs", "step_free": false, "asset_id": "stairs-long", "fare_zone_id": "zone-a" }));

    let pkg = graph_pkg(&g);

    // Case A: 6 m walk after gate -> lookahead appended + stairs show ~20 steps.
    let short_hop = guide(&pkg, &request(&pkg, 1, 5, Profile::Shortest), &Labels::default());
    let gate_a = short_hop.steps.iter().find(|s| s.asset_id.as_deref() == Some("gate-short")).unwrap();
    assert_eq!(
        gate_a.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())),
        Some(("改札内へ入場・通過後すぐ階段（2Fへ）", "Enter the paid area · take the stairs to 2F right past the gate"))
    );
    let stairs_a = short_hop.steps.iter().find(|s| s.asset_id.as_deref() == Some("stairs-20")).unwrap();
    assert_eq!(stairs_a.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("約20段", "~20 steps")));

    // Case B: 0 m walk after gate -> lookahead appended directly.
    let zero_hop = guide(&pkg, &request(&pkg, 11, 14, Profile::Shortest), &Labels::default());
    let gate_b = zero_hop.steps.iter().find(|s| s.asset_id.as_deref() == Some("gate-zero")).unwrap();
    assert_eq!(
        gate_b.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())),
        Some(("改札内へ入場・通過後すぐエスカレーター（2Fへ）", "Enter the paid area · take the escalator to 2F right past the gate"))
    );

    // Case C: 15 m walk after gate -> NO lookahead appended.
    let long_hop = guide(&pkg, &request(&pkg, 21, 25, Profile::Shortest), &Labels::default());
    let gate_c = long_hop.steps.iter().find(|s| s.asset_id.as_deref() == Some("gate-long")).unwrap();
    assert_eq!(gate_c.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("改札内へ入場", "Enter the paid area")));
}

#[test]
fn step_free_tight_clearance_warning_on_walk_gate_connector_and_multi_leg_isolation() {
    let mut g = GraphAuthor::new();
    // L-shaped walk (1 -> 2 wide 2.0 m, 90° left turn at 2, 2 -> 3 tight 0.85 m),
    // then tight 0.85 m gate (3 -> 4), then tight 0.84 m elevator (4 -> 5),
    // then boundary 0.90 m walk (5 -> 6) and unknown-width walk (6 -> 7).
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 20.0, LEVEL_1F, "gate");
    g.node(4, 20.0, 22.0, LEVEL_1F, "elevator");
    g.node(5, 20.0, 22.0, LEVEL_2F, "elevator");
    g.node(6, 40.0, 22.0, LEVEL_2F, "walk");
    g.node(7, 40.0, 42.0, LEVEL_2F, "walk");

    g.edge(1, 2, json!({ "width_m": 2.0 }));
    g.edge(2, 3, json!({ "width_m": 0.85 }));
    g.edge(3, 4, json!({ "fare_gate": true, "asset_id": "gate-tight", "width_m": 0.85 }));
    g.edge(4, 5, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-tight", "width_m": 0.84, "fare_zone_id": "zone-a" }));
    g.edge(5, 6, json!({ "width_m": 0.90, "fare_zone_id": "zone-a" }));
    g.edge(6, 7, json!({ "fare_zone_id": "zone-a" })); // unknown width

    let pkg = graph_pkg(&g);

    // 1. Under StepFree:
    let sf = guide(&pkg, &request(&pkg, 1, 7, Profile::StepFree), &Labels::default());
    // Walk leg 1 (1 -> 2, width 2.0 m): NO tight-clearance warning!
    let leg1 = &sf.steps[1];
    assert_eq!(leg1.maneuver, Maneuver::Continue);
    assert_eq!(leg1.detail, None, "wide leg before corner must NOT receive tight-clearance warning");

    // Walk leg 2 (2 -> 3, width 0.85 m): emits tight-clearance warning ONLY on this leg!
    let leg2 = &sf.steps[2];
    assert_eq!(leg2.maneuver, Maneuver::TurnLeft);
    assert_eq!(leg2.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("通路幅がやや狭め（85cm）", "Tight clearance (85 cm)")));

    // Gate (3 -> 4, width 0.85 m): combines cleanly with gate detail + lookahead.
    let gate = sf.steps.iter().find(|s| s.asset_id.as_deref() == Some("gate-tight")).unwrap();
    let gate_d = gate.detail.as_ref().expect("gate detail");
    assert!(gate_d.ja.starts_with("改札内へ入場"), "got {}", gate_d.ja);
    assert!(gate_d.ja.ends_with("・幅がやや狭め（85cm）"), "got {}", gate_d.ja);
    assert!(gate_d.en.starts_with("Enter the paid area"), "got {}", gate_d.en);
    assert!(gate_d.en.ends_with(" · tight clearance (85 cm)"), "got {}", gate_d.en);

    // Elevator (4 -> 5, width 0.84 m): combines cleanly with floor span detail.
    let ev = sf.steps.iter().find(|s| s.asset_id.as_deref() == Some("ev-tight")).unwrap();
    assert_eq!(ev.detail.as_ref().map(|d| (d.ja.as_str(), d.en.as_str())), Some(("1F → 2F・通路幅がやや狭め（84cm）", "1F → 2F · tight clearance (84 cm)")));

    // Walk legs after elevator (5 -> 6 width 0.90 m, 6 -> 7 unknown width): NEITHER emits warning!
    let ev_idx = sf.steps.iter().position(|s| s.asset_id.as_deref() == Some("ev-tight")).unwrap();
    for after_step in &sf.steps[ev_idx + 1..] {
        assert_eq!(after_step.detail, None, "0.90 m and unknown-width steps must NOT warn: {:?}", after_step.detail);
    }

    // 2. Non-StepFree profiles (Fastest, Shortest, Assisted) MUST NOT emit tight-clearance warnings.
    for profile in [Profile::Fastest, Profile::Shortest, Profile::Assisted] {
        let guided = guide(&pkg, &request(&pkg, 1, 7, profile), &Labels::default());
        for step in &guided.steps {
            if let Some(d) = &step.detail {
                assert!(
                    !d.en.to_ascii_lowercase().contains("tight clearance") && !d.ja.contains("やや狭め"),
                    "{profile:?} must not emit tight-clearance warning, got {d:?}"
                );
            }
        }
    }
}

// ------------------------------------ PR-NAV1: zigzag collapse, degree-2 bend suppression & vestibule turns

#[test]
fn opposite_sign_zigzag_micro_turns_collapse_without_spurious_steps() {
    // 1. Sharp 90° left then 90° right 3.0 m sideways jog around a pillar/gate apron
    //    (span = 3.0 m < 3.5 m, net = 0° < 25°): collapses completely into one Continue step!
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 3.0, LEVEL_1F, "walk");
    g.node(4, 45.0, 3.0, LEVEL_1F, "walk");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(3, 4, json!({}));
    let pkg = graph_pkg(&g);
    let guided = guide(&pkg, &request(&pkg, 1, 4, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&guided), [Maneuver::Start, Maneuver::Continue, Maneuver::Arrive]);

    // 2. Diagonal +45° / -45° micro-jog at degree-3 junctions (span = 2.83 m < 3.5 m, net = 0°):
    //    also collapses completely so no spurious "Bear left" is stranded!
    let mut g2 = GraphAuthor::new();
    g2.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g2.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g2.node(3, 22.0, 2.0, LEVEL_1F, "walk");
    g2.node(4, 45.0, 2.0, LEVEL_1F, "walk");
    g2.node(10, 20.0, -10.0, LEVEL_1F, "walk");
    g2.node(11, 22.0, 12.0, LEVEL_1F, "walk");
    for (a, b) in [(1, 2), (2, 3), (3, 4), (2, 10), (3, 11)] {
        g2.edge(a, b, json!({}));
    }
    let pkg2 = graph_pkg(&g2);
    let guided2 = guide(&pkg2, &request(&pkg2, 1, 4, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&guided2), [Maneuver::Start, Maneuver::Continue, Maneuver::Arrive]);
}

#[test]
fn degree_two_slight_bend_suppressed_while_junction_slight_and_degree_two_elbow_preserved() {
    let diag = 25.0 * std::f64::consts::FRAC_1_SQRT_2;

    // 1. Unbranched curved corridor: 45° bend at degree-2 node -> NO "Bear left"!
    let mut deg2 = GraphAuthor::new();
    deg2.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    deg2.node(2, 25.0, 0.0, LEVEL_1F, "walk");
    deg2.node(3, 25.0 + diag, diag, LEVEL_1F, "walk");
    deg2.edge(1, 2, json!({}));
    deg2.edge(2, 3, json!({}));
    let pkg_deg2 = graph_pkg(&deg2);
    let g_deg2 = guide(&pkg_deg2, &request(&pkg_deg2, 1, 3, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&g_deg2), [Maneuver::Start, Maneuver::Continue, Maneuver::Arrive]);

    // 2. Curved single edge with a 45° intermediate `via` waypoint -> inherently degree 2 -> suppressed!
    let mut via_bend = GraphAuthor::new();
    via_bend.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    via_bend.node(2, 25.0 + diag, diag, LEVEL_1F, "walk");
    let (v_lon, v_lat) = via_bend.geo.lon_lat(25.0, 0.0);
    via_bend.edge(1, 2, json!({ "via": [[v_lon, v_lat, LEVEL_1F.1]] }));
    let pkg_via = graph_pkg(&via_bend);
    let g_via = guide(&pkg_via, &request(&pkg_via, 1, 2, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&g_via), [Maneuver::Start, Maneuver::Continue, Maneuver::Arrive]);

    // 3. Degree-3 junction with a 45° fork -> KEPT as SlightLeft!
    deg2.node(4, 40.0, 0.0, LEVEL_1F, "walk");
    deg2.edge(2, 4, json!({}));
    let pkg_deg3 = graph_pkg(&deg2);
    let g_deg3 = guide(&pkg_deg3, &request(&pkg_deg3, 1, 3, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&g_deg3), [Maneuver::Start, Maneuver::Continue, Maneuver::SlightLeft, Maneuver::Arrive]);

    // 4. Unbranched 90° L-shaped corridor (degree == 2, |turn| >= 60°) -> KEPT as TurnLeft!
    let mut elbow = GraphAuthor::new();
    elbow.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    elbow.node(2, 25.0, 0.0, LEVEL_1F, "walk");
    elbow.node(3, 25.0, 25.0, LEVEL_1F, "walk");
    elbow.edge(1, 2, json!({}));
    elbow.edge(2, 3, json!({}));
    let pkg_elbow = graph_pkg(&elbow);
    let g_elbow = guide(&pkg_elbow, &request(&pkg_elbow, 1, 3, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&g_elbow), [Maneuver::Start, Maneuver::Continue, Maneuver::TurnLeft, Maneuver::Arrive]);
}

#[test]
fn sharp_vestibule_turn_preserved_below_seven_metres() {
    // 1. Walk east 20 m, turn 90° left into a 4 m elevator alcove, then ride elevator to 2F.
    //    `remaining = 4.0 m` is `< MIN_LEG_M (7.0)` but `>= VESTIBULE_MIN_LEG_M (2.5)`:
    //    the 90° TurnLeft into the alcove MUST be preserved!
    let mut g = GraphAuthor::new();
    g.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g.node(3, 20.0, 4.0, LEVEL_1F, "elevator");
    g.node(4, 20.0, 4.0, LEVEL_2F, "elevator");
    g.edge(1, 2, json!({}));
    g.edge(2, 3, json!({}));
    g.edge(3, 4, json!({ "connector": "elevator", "step_free": true, "asset_id": "ev-alcove" }));
    let pkg = graph_pkg(&g);
    let guided = guide(&pkg, &request(&pkg, 1, 4, Profile::StepFree), &Labels::default());
    assert_eq!(maneuvers(&guided), [Maneuver::Start, Maneuver::Continue, Maneuver::TurnLeft, Maneuver::TakeElevator, Maneuver::Arrive]);

    // 2. Two 90° turns separated by a 4.0 m vestibule (east 20 m -> north 4 m -> east 20 m):
    //    span = 4.0 m >= ZIGZAG_MAX_SPAN_M (3.5) and >= VESTIBULE_MIN_LEG_M (2.5) -> both turns preserved!
    let mut g2 = GraphAuthor::new();
    g2.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g2.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g2.node(3, 20.0, 4.0, LEVEL_1F, "walk");
    g2.node(4, 40.0, 4.0, LEVEL_1F, "walk");
    g2.edge(1, 2, json!({}));
    g2.edge(2, 3, json!({}));
    g2.edge(3, 4, json!({}));
    let pkg2 = graph_pkg(&g2);
    let guided2 = guide(&pkg2, &request(&pkg2, 1, 4, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&guided2), [Maneuver::Start, Maneuver::Continue, Maneuver::TurnLeft, Maneuver::TurnRight, Maneuver::Arrive]);

    // 3. Gentle 45° junction turn with a 4 m remaining leg still respects `MIN_LEG_M = 7.0` (suppressed).
    let d4 = 4.0 * std::f64::consts::FRAC_1_SQRT_2;
    let mut g3 = GraphAuthor::new();
    g3.node(1, 0.0, 0.0, LEVEL_1F, "walk");
    g3.node(2, 20.0, 0.0, LEVEL_1F, "walk");
    g3.node(3, 20.0 + d4, d4, LEVEL_1F, "walk");
    g3.node(4, 35.0, 0.0, LEVEL_1F, "walk");
    for (a, b) in [(1, 2), (2, 3), (2, 4)] {
        g3.edge(a, b, json!({}));
    }
    let pkg3 = graph_pkg(&g3);
    let guided3 = guide(&pkg3, &request(&pkg3, 1, 3, Profile::Fastest), &Labels::default());
    assert_eq!(maneuvers(&guided3), [Maneuver::Start, Maneuver::Continue, Maneuver::Arrive]);
}
