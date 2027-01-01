//! Car choice contract (SPEC §5, PLAN Stage 0 `knz-transit` acceptance tests).
mod common;

use common::*;
use knz_core::Fence;
use knz_core::Profile;
use knz_transit::calibration::{Evidence, ValidFace};
use knz_transit::car::{
    choose_car, k_at_b, CalibrationFault, CarAdvice, CarChoice, CarLabel, CarQuery, CarSide, CostError, FacilityCar, NoCarReason, PickReason, Side, SideCosts,
    Tier,
};
use knz_transit::ids::FormationId;
use serde_json::{json, Value};

/// StepFree seconds from the fixture's entrance to cars 6 to 1 (`k = 0..6`), measured in Slice 0.1.
const ALL_LIFTS: [f64; 6] = [200.994, 184.994, 168.994, 153.298, 137.298, 153.298];

struct Ride {
    a: ValidFace,
    b: ValidFace,
    costs_a: SideCosts,
    costs_b: SideCosts,
}

impl Ride {
    fn new(a: ValidFace, b: ValidFace, seconds_a: &[Option<f64>], seconds_b: &[Option<f64>]) -> Self {
        let costs_a = SideCosts::new(&a, &table(&a, seconds_a), FENCE).unwrap();
        let costs_b = SideCosts::new(&b, &table(&b, seconds_b), FENCE).unwrap();
        Self { a, b, costs_a, costs_b }
    }

    fn query(&self) -> CarQuery<'_> {
        CarQuery {
            profile: Profile::StepFree,
            a: CarSide { face: Some(&self.a), costs: Some(&self.costs_a), fence: FENCE, outage: false },
            b: CarSide { face: Some(&self.b), costs: Some(&self.costs_b), fence: FENCE, outage: false },
            active_walk: None,
            reversals: 0,
            known_cars: None,
            facility: &[],
            refused: &[],
        }
    }

    fn choose<'s>(&'s self, edit: impl FnOnce(&mut CarQuery<'s>)) -> CarChoice {
        let mut q = self.query();
        edit(&mut q);
        choose_car(&q, |_| true).unwrap()
    }
}

fn one(choice: &CarChoice) -> &knz_transit::CarPick {
    match &choice.advice {
        CarAdvice::One(pick) => pick,
        other => panic!("expected one pick, got {other:?}"),
    }
}

fn formation(doc: &mut Value) -> &mut Value {
    &mut doc["faces"][0]["formations"][0]
}

/// The worked example: nose 135 m, sign +1, six 20 m cars numbered `[6,5,4,3,2,1]`; a lift near 45 m.
#[test]
fn worked_example_is_car_2() {
    let (a, b) = (face(A, |_| {}), face(B, |_| {}));
    let f = &a.face().formations[0];
    assert_eq!((0..6).map(|k| f.car_s_mm(k).unwrap()).collect::<Vec<_>>(), [125_000, 105_000, 85_000, 65_000, 45_000, 25_000]);
    let ride = Ride::new(a, b, &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    let pick = one(&choice);
    assert_eq!((pick.k, pick.label, pick.tier), (4, CarLabel::Number(2), Tier::CalibratedFused));
    assert_eq!((pick.wait_node, pick.wait_offset_mm, pick.alight_node), (434, 0, 434));
    assert_eq!((pick.walk_a_ms, pick.walk_b_ms), (137_298, 137_298));
    assert_eq!(pick.reason, PickReason::StepFreeLift);
    assert_eq!(pick.wheelchair_space, Some(true));
    assert!(choice.faults.is_empty());
}

/// The same platform described from the other end: nose 15 m, sign −1.
fn mirror(doc: &mut Value) {
    let face = &mut doc["faces"][0];
    face["axis_mm"] = json!([[75000, -17000, -6000], [-75000, -17000, -6000]]);
    for a in face["access"].as_array_mut().unwrap() {
        let s = 150_000 - a["s_mm"].as_i64().unwrap();
        a["s_mm"] = json!(s);
        a["clear_mm"] = json!([s - 10_000, s + 10_000]);
    }
    face["formations"][0]["nose_s_mm"] = json!(15_000);
    face["formations"][0]["travel_sign"] = json!(-1);
}

#[test]
fn mirrored_axis_is_still_car_2() {
    let (a, b) = (face(A, mirror), face(B, mirror));
    assert_eq!(a.face().formations[0].car_s_mm(4), Some(105_000));
    let ride = Ride::new(a, b, &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    let pick = one(&choice);
    assert_eq!((pick.k, pick.label, pick.wait_node), (4, CarLabel::Number(2), 434));
}

#[test]
fn reversed_numbers_give_car_5() {
    let reversed = |doc: &mut Value| formation(doc)["numbers_front_to_back"] = json!([1, 2, 3, 4, 5, 6]);
    let ride = Ride::new(face(A, reversed), face(B, reversed), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    assert_eq!((one(&choice).k, one(&choice).label), (4, CarLabel::Number(5)));
}

#[test]
fn reversing_train_maps_k() {
    assert_eq!(k_at_b(4, 6, 1), 1);
    assert_eq!(k_at_b(4, 6, 2), 4);
    assert_eq!(k_at_b(4, 6, 0), 4);
    assert_eq!(k_at_b(0, 6, 3), 5);

    // After one reversal car 2 leads with car 1: B's front is A's back.
    let b = face(B, |doc| formation(doc)["numbers_front_to_back"] = json!([1, 2, 3, 4, 5, 6]));
    let a = face(A, |_| {});
    // Flat at A; at B the lift is at 105 m, where k_B = 1 stands.
    let mut at_b = [300.0; 6];
    at_b[1] = 100.0;
    let ride = Ride::new(a, b, &by_k([150.0; 6]), &by_k(at_b));
    let choice = ride.choose(|q| q.reversals = 1);
    let pick = one(&choice);
    assert_eq!((pick.k, pick.label, pick.alight_node), (4, CarLabel::Number(2), 431));
    assert!(choice.faults.is_empty());
}

#[test]
fn number_disagreement_falls_back_to_ordinal() {
    let b = face(B, |doc| formation(doc)["numbers_front_to_back"] = json!([1, 2, 3, 4, 5, 6]));
    let ride = Ride::new(face(A, |_| {}), b, &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    let pick = one(&choice);
    assert_eq!((pick.k, pick.label, pick.tier), (4, CarLabel::FromFront { nth: 5, of: 6 }, Tier::GeometricOnly));
    let id = FormationId::new("synthetic-6").unwrap();
    assert_eq!(choice.faults, [CalibrationFault::NumberDisagreement { formation_id: id, k: 4, a: 2, b: 5 }]);
}

#[test]
fn near_tie_uses_a_walk() {
    for (gap_s, expected_k) in [(9.0, 1), (10.0, 1), (11.0, 4)] {
        let mut at_b = [200.0; 6];
        at_b[4] = 100.0;
        at_b[1] = 100.0 + gap_s;
        let mut at_a = [200.0; 6];
        at_a[1] = 50.0;
        at_a[4] = 80.0;
        let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k(at_a), &by_k(at_b));
        assert_eq!(one(&ride.choose(|_| {})).k, expected_k, "{gap_s} s apart");
    }
    // Equal walks at both ends: the car nearer the middle, then the lower k.
    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k([100.0; 6]), &by_k([100.0; 6]));
    assert_eq!(one(&ride.choose(|_| {})).k, 2);
}

fn add_formation(doc: &mut Value, formation: Value) {
    doc["faces"][0]["formations"].as_array_mut().unwrap().push(formation);
}

fn eight_cars() -> Value {
    json!({"formation_id": "synthetic-8", "cars": 8, "car_pitch_mm": 18000, "nose_s_mm": 135000, "travel_sign": 1,
        "numbers_front_to_back": [8, 7, 6, 5, 4, 3, 2, 1], "wheelchair_k": null,
        "stop_evidence": "synthetic", "numbering_evidence": "synthetic"})
}

#[test]
fn unknown_length_lists_formations() {
    let edit = |doc: &mut Value| add_formation(doc, eight_cars());
    let ride = Ride::new(face(A, edit), face(B, edit), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    let CarAdvice::ByFormation(picks) = &choice.advice else { panic!("{:?}", choice.advice) };
    let answers: Vec<_> = picks.iter().map(|p| (p.formation_id.as_str(), p.k, p.label)).collect();
    assert_eq!(answers, [("synthetic-6", 4, CarLabel::Number(2)), ("synthetic-8", 4, CarLabel::Number(4))]);
    // Guidance walks to the shortest A walk until the length is known.
    assert_eq!(choice.advice.guidance_pick().unwrap().formation_id.as_str(), "synthetic-6");

    // A known length gives one answer.
    let known = ride.choose(|q| q.known_cars = Some(8));
    assert_eq!((one(&known).formation_id.as_str(), one(&known).label), ("synthetic-8", CarLabel::Number(4)));
    let unmatched = ride.choose(|q| q.known_cars = Some(10));
    assert_eq!(unmatched.advice, CarAdvice::None(NoCarReason::Uncalibrated));
}

#[test]
fn same_number_for_all_lengths_is_one_answer() {
    // Seven cars: the six-car set and one more at the back, numbered 7.
    let seven = json!({"formation_id": "synthetic-7", "cars": 7, "car_pitch_mm": 20000, "nose_s_mm": 135000, "travel_sign": 1,
        "numbers_front_to_back": [6, 5, 4, 3, 2, 1, 7], "wheelchair_k": [1],
        "stop_evidence": "synthetic", "numbering_evidence": "synthetic"});
    let edit = |doc: &mut Value| add_formation(doc, seven.clone());
    let ride = Ride::new(face(A, edit), face(B, edit), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    assert_eq!((one(&choice).k, one(&choice).label), (4, CarLabel::Number(2)));
}

#[test]
fn uncovered_cars_are_never_offered() {
    // Only the access point at 45 m has a clear interval that reaches a car.
    let narrow = |doc: &mut Value| {
        for a in doc["faces"][0]["access"].as_array_mut().unwrap() {
            let s = a["s_mm"].as_i64().unwrap();
            let clear = if s == 45_000 { [35_000, 55_000] } else { [s - 100, s - 100] };
            a["clear_mm"] = json!(clear);
            a["s_mm"] = json!(clear[0].max(s - 100));
        }
    };
    let (a, b) = (face(A, narrow), face(B, narrow));
    let ride = Ride::new(a, b, &by_k([100.0; 6]), &by_k([100.0; 6]));
    let choice = ride.choose(|_| {});
    assert_eq!((one(&choice).k, one(&choice).reason), (4, PickReason::OnlyOption));
}

#[test]
fn step_free_reasons_and_outage() {
    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k(ALL_LIFTS), &[None; 6]);
    assert_eq!(ride.choose(|_| {}).advice, CarAdvice::None(NoCarReason::NoStepFreeExit));
    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &[None; 6], &by_k(ALL_LIFTS));
    assert_eq!(ride.choose(|_| {}).advice, CarAdvice::None(NoCarReason::NoStepFreeEntry));

    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let outage = ride.choose(|q| q.b.outage = true);
    assert_eq!(one(&outage).reason, PickReason::AvoidsOutage);
    let fastest = ride.choose(|q| q.profile = Profile::Fastest);
    assert_eq!(one(&fastest).reason, PickReason::ShortestExit);
    assert_eq!(fastest.wheelchair_option, None);

    // Nothing catchable.
    assert_eq!(choose_car(&ride.query(), |_| false).unwrap().advice, CarAdvice::None(NoCarReason::NoCatchableCar));
    // Only cars with a short enough A walk are kept.
    let near = choose_car(&ride.query(), |walk_a_ms| walk_a_ms >= 180_000).unwrap();
    assert_eq!(one(&near).k, 1);
}

#[test]
fn wheelchair_space_is_reported_and_offered() {
    // Car 2 (k = 4) has no space here; k = 1 and k = 5 do.
    let edit = |doc: &mut Value| formation(doc)["wheelchair_k"] = json!([1, 5]);
    let ride = Ride::new(face(A, edit), face(B, edit), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    assert_eq!((one(&choice).k, one(&choice).wheelchair_space), (4, Some(false)));
    let option = choice.wheelchair_option.unwrap();
    assert_eq!((option.k, option.label, option.wheelchair_space), (5, CarLabel::Number(1), Some(true)));

    let unknown = |doc: &mut Value| formation(doc)["wheelchair_k"] = Value::Null;
    let ride = Ride::new(face(A, unknown), face(B, unknown), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = ride.choose(|_| {});
    assert_eq!((one(&choice).wheelchair_space, choice.wheelchair_option), (None, None));
}

#[test]
fn refused_car_is_dropped_and_choice_repeats() {
    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let refused = [(FormationId::new("synthetic-6").unwrap(), 4)];
    let choice = ride.choose(|q| q.refused = &refused);
    assert!(matches!(one(&choice).k, 3 | 5));
}

#[test]
fn facility_row_that_disagrees_gives_position_from_front() {
    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let id = FormationId::new("synthetic-6").unwrap();
    let agree = [FacilityCar { side: Side::B, node_id: 434, formation_id: id.clone(), number: 2 }];
    assert_eq!(one(&ride.choose(|q| q.facility = &agree)).label, CarLabel::Number(2));
    // Another lift is not a conflict.
    let elsewhere = [FacilityCar { side: Side::B, node_id: 411, formation_id: id.clone(), number: 4 }];
    assert_eq!(one(&ride.choose(|q| q.facility = &elsewhere)).label, CarLabel::Number(2));
    let disagree = [FacilityCar { side: Side::B, node_id: 434, formation_id: id.clone(), number: 3 }];
    let choice = ride.choose(|q| q.facility = &disagree);
    assert_eq!((one(&choice).label, one(&choice).tier), (CarLabel::FromFront { nth: 5, of: 6 }, Tier::GeometricOnly));
    assert_eq!(choice.faults, [CalibrationFault::FacilityDisagreement { formation_id: id, node_id: 434, geometry: 2, facility: 3 }]);
}

#[test]
fn stale_cost_table_is_refused() {
    let a = face(A, |_| {});
    let newer = Fence { package_generation: 1, overlay_revision: 1 };
    assert_eq!(SideCosts::new(&a, &table(&a, &by_k(ALL_LIFTS)), newer), Err(CostError::StaleFence { table: FENCE, current: newer }));
    let mut missing = table(&a, &by_k(ALL_LIFTS));
    missing.rows.pop();
    assert_eq!(SideCosts::new(&a, &missing, FENCE), Err(CostError::MissingRow { node_id: 412 }));

    // Costs priced before an outage are refused once the session's fence moves on.
    let ride = Ride::new(face(A, |_| {}), face(B, |_| {}), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let mut q = ride.query();
    q.b.fence = newer;
    assert_eq!(choose_car(&q, |_| true), Err(CostError::StaleFence { table: FENCE, current: newer }));
}

const EVIDENCE: [Evidence; 6] =
    [Evidence::OperatorDiagram, Evidence::FieldSurvey, Evidence::OdptFacility, Evidence::GeometryOnly, Evidence::Synthetic, Evidence::Unknown];

fn evidence_name(e: Evidence) -> Value {
    serde_json::to_value(e).unwrap()
}

/// Property: over random missing fields, advice needs evidence, and a printed
/// number needs strong stop and numbering evidence on both faces. Never a default car.
#[test]
fn no_evidence_gives_no_car() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut seen_number = 0;
    let mut seen_none = 0;
    let mut seen_front = 0;
    for _ in 0..400 {
        struct SideSpec {
            present: bool,
            stop: Evidence,
            numbering: Evidence,
            nose: bool,
            numbers: bool,
            costs: Vec<Option<f64>>,
        }
        let spec = |rng: &mut Rng| SideSpec {
            present: !rng.chance(10),
            stop: EVIDENCE[rng.below(6) as usize],
            numbering: EVIDENCE[rng.below(6) as usize],
            nose: !rng.chance(25),
            numbers: !rng.chance(25),
            costs: (0..6).map(|_| (!rng.chance(25)).then(|| 60.0 + rng.below(240) as f64)).collect(),
        };
        let (sa, sb) = (spec(&mut rng), spec(&mut rng));
        let other_id = rng.chance(10);
        let make = |id: &str, s: &SideSpec, rename: bool| {
            face(id, |doc| {
                let f = formation(doc);
                f["stop_evidence"] = evidence_name(s.stop);
                f["numbering_evidence"] = evidence_name(s.numbering);
                if !s.nose {
                    f["nose_s_mm"] = Value::Null;
                }
                if !s.numbers {
                    f["numbers_front_to_back"] = Value::Null;
                }
                if rename {
                    f["formation_id"] = json!("synthetic-6-other");
                }
            })
        };
        let ride = Ride::new(make(A, &sa, false), make(B, &sb, other_id), &sa.costs, &sb.costs);
        let mut q = ride.query();
        q.profile = Profile::Fastest;
        if !sa.present {
            q.a.face = None;
        }
        if !sb.present {
            q.b.face = None;
        }
        let choice = choose_car(&q, |_| true).unwrap();

        let geometry = |s: &SideSpec| s.present && s.nose && s.stop != Evidence::Unknown;
        let strong = |e: Evidence| e != Evidence::Unknown && e != Evidence::GeometryOnly;
        let numbered = |s: &SideSpec| strong(s.stop) && strong(s.numbering) && s.numbers;
        let any_pair_costed = (0..6).any(|i| sa.costs[i].is_some() && sb.costs[i].is_some());
        let labels: Vec<CarLabel> = match &choice.advice {
            CarAdvice::One(p) => vec![p.label],
            CarAdvice::ByFormation(ps) => ps.iter().map(|p| p.label).collect(),
            CarAdvice::None(_) => Vec::new(),
        };
        if !(geometry(&sa) && geometry(&sb)) || other_id || !any_pair_costed {
            assert!(matches!(choice.advice, CarAdvice::None(_)), "advice without evidence: {:?}", choice.advice);
            seen_none += 1;
            continue;
        }
        assert_eq!(labels.len(), 1);
        match labels[0] {
            CarLabel::Number(_) => {
                assert!(numbered(&sa) && numbered(&sb), "a printed number without evidence: {:?}", choice.advice);
                seen_number += 1;
            }
            CarLabel::FromFront { of, .. } => {
                assert_eq!(of, 6);
                assert!(!(numbered(&sa) && numbered(&sb)));
                seen_front += 1;
            }
        }
    }
    assert!(seen_number > 10 && seen_none > 50 && seen_front > 50, "{seen_number} {seen_none} {seen_front}");
}

/// A 6-car formation with a good answer (car 2) never speaks for another
/// length that has none, whatever that one lacks and on whichever face.
#[test]
fn a_formation_without_an_answer_blocks_the_single_car() {
    type Edit = fn(&mut Value);
    let with_eight = |edit: Edit| {
        move |doc: &mut Value| {
            let mut eight = eight_cars();
            edit(&mut eight);
            add_formation(doc, eight);
        }
    };
    let same: Edit = |_| {};
    let no_stop: Edit = |f| f["nose_s_mm"] = Value::Null;
    let no_evidence: Edit = |f| f["stop_evidence"] = json!("unknown");
    let other_length: Edit = |f| {
        f["cars"] = json!(7);
        f["numbers_front_to_back"] = json!([7, 6, 5, 4, 3, 2, 1]);
    };
    let eight = |reason| vec![("synthetic-8", 8, reason)];
    let uncalibrated = NoCarReason::Uncalibrated;
    for (what, a, b, expected) in [
        ("no stop position at A", face(A, with_eight(no_stop)), face(B, with_eight(same)), eight(uncalibrated)),
        ("no stop evidence at B", face(A, with_eight(same)), face(B, with_eight(no_evidence)), eight(uncalibrated)),
        ("listed at A only", face(A, with_eight(same)), face(B, |_| {}), eight(uncalibrated)),
        ("listed at B only", face(A, |_| {}), face(B, with_eight(same)), eight(uncalibrated)),
        (
            "another length at B",
            face(A, with_eight(same)),
            face(B, with_eight(other_length)),
            vec![("synthetic-8", 7, uncalibrated), ("synthetic-8", 8, uncalibrated)],
        ),
    ] {
        let ride = Ride::new(a, b, &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
        let choice = ride.choose(|_| {});
        let CarAdvice::ByFormation(picks) = &choice.advice else { panic!("{what}: {:?}", choice.advice) };
        assert_eq!(picks.iter().map(|p| (p.formation_id.as_str(), p.label)).collect::<Vec<_>>(), [("synthetic-6", CarLabel::Number(2))], "{what}");
        assert_eq!(choice.no_advice.iter().map(|n| (n.formation_id.as_str(), n.cars, n.reason)).collect::<Vec<_>>(), expected, "{what}");
        // A stated length leaves one formation: one answer, or none.
        let six = ride.choose(|q| q.known_cars = Some(6));
        assert_eq!((one(&six).label, six.no_advice.len()), (CarLabel::Number(2), 0), "{what}");
        assert_eq!(ride.choose(|q| q.known_cars = Some(8)).advice, CarAdvice::None(uncalibrated), "{what}");
    }

    // Calibrated, but no access point covers a car: only 45 m is reachable, and no 8-car door stands there.
    let narrow = |doc: &mut Value| {
        let mut eight = eight_cars();
        eight["car_pitch_mm"] = json!(5_000);
        add_formation(doc, eight);
        for a in doc["faces"][0]["access"].as_array_mut().unwrap() {
            let s = a["s_mm"].as_i64().unwrap();
            a["clear_mm"] = json!([s - 100, s + 100]);
        }
    };
    let mut only_45 = vec![None; 6];
    only_45[1] = Some(100.0);
    let mut ride = Ride::new(face(A, narrow), face(B, narrow), &only_45, &only_45);
    let choice = ride.choose(|q| q.profile = Profile::Fastest);
    assert!(matches!(&choice.advice, CarAdvice::ByFormation(picks) if picks.len() == 1), "{:?}", choice.advice);
    assert_eq!((choice.no_advice[0].cars, choice.no_advice[0].reason), (8, NoCarReason::NoCoveredCar));

    // Calibrated and covered, but no car of that length can be caught.
    let eight_far = |doc: &mut Value| {
        let mut eight = eight_cars();
        eight["car_pitch_mm"] = json!(5_000);
        add_formation(doc, eight);
    };
    ride = Ride::new(face(A, eight_far), face(B, eight_far), &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
    let choice = choose_car(&ride.query(), |walk_a_ms| walk_a_ms < 140_000).unwrap();
    assert!(matches!(&choice.advice, CarAdvice::ByFormation(picks) if picks.len() == 1 && picks[0].k == 4), "{:?}", choice.advice);
    assert_eq!((choice.no_advice[0].cars, choice.no_advice[0].reason), (8, NoCarReason::NoCatchableCar));
}

/// Fences are checked, and a cut step-free exit is refused, before a missing
/// face, missing costs or missing calibration ends the choice.
#[test]
fn fences_and_reachability_come_before_missing_calibration() {
    let newer = Fence { package_generation: 1, overlay_revision: 1 };
    let no_stop = |doc: &mut Value| formation(doc)["nose_s_mm"] = Value::Null;
    type Strip = for<'q> fn(&mut CarQuery<'q>);
    let strips: [(&str, Strip); 4] = [
        ("nothing missing", |_| {}),
        ("no faces", |q| (q.a.face, q.b.face) = (None, None)),
        ("unmatched length", |q| q.known_cars = Some(10)),
        ("no face at A", |q| q.a.face = None),
    ];
    for calibrated in [true, false] {
        let faces = || if calibrated { (face(A, |_| {}), face(B, |_| {})) } else { (face(A, no_stop), face(B, no_stop)) };
        for (what, strip) in strips {
            let what = format!("{what}, calibrated: {calibrated}");
            let (a, b) = faces();
            let ride = Ride::new(a, b, &by_k(ALL_LIFTS), &by_k(ALL_LIFTS));
            let stale = Err(CostError::StaleFence { table: FENCE, current: newer });
            let edits: [(&str, Strip); 2] = [("A", |q| q.a.fence.overlay_revision = 1), ("B", |q| q.b.fence.overlay_revision = 1)];
            for (side, edit) in edits {
                let mut q = ride.query();
                strip(&mut q);
                edit(&mut q);
                assert_eq!(choose_car(&q, |_| true), stale, "{what}: stale {side}");
            }
            // The other table is not priced at all.
            let mut q = ride.query();
            strip(&mut q);
            q.a.costs = None;
            q.b.fence = newer;
            assert_eq!(choose_car(&q, |_| true), stale, "{what}: stale B, A not priced");

            for (at_a, at_b, reason) in [
                (by_k(ALL_LIFTS), vec![None; 6], NoCarReason::NoStepFreeExit),
                (vec![None; 6], vec![None; 6], NoCarReason::NoStepFreeExit),
                (vec![None; 6], by_k(ALL_LIFTS), NoCarReason::NoStepFreeEntry),
            ] {
                let (a, b) = faces();
                let cut = Ride::new(a, b, &at_a, &at_b);
                for profile in [Profile::StepFree, Profile::Assisted] {
                    let mut q = cut.query();
                    strip(&mut q);
                    q.profile = profile;
                    assert_eq!(choose_car(&q, |_| true).unwrap().advice, CarAdvice::None(reason), "{what}");
                }
            }
        }
    }
}
