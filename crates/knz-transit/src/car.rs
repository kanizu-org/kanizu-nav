//! Which car to board (SPEC §5).
//!
//! No evidence means no car advice: there is no default car (invariant 1).
//! Each session prices only its own station; this module joins the two
//! plain cost tables, and refuses a table priced under an old fence.

use knz_core::routing::graph::TimeModel;
use knz_core::routing::CostTable;
use knz_core::{Fence, Profile};
use serde::{Deserialize, Serialize};

use crate::calibration::{Face, Formation, Strength, ValidFace};
use crate::ids::FormationId;

/// Cars whose B walk is within this of the best are near ties; A decides between them.
pub const NEAR_TIE_MS: i64 = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CostError {
    /// The table was priced under another fence: an outage or a new package changed the station since.
    StaleFence { table: Fence, current: Fence },
    /// The table has no row for an access node of the face.
    MissingRow { node_id: u32 },
}

/// Walk costs to (at A) or from (at B) each access point of one face, in
/// milliseconds, under the fence they were priced with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SideCosts {
    fence: Fence,
    access_ms: Vec<Option<i64>>,
}

impl SideCosts {
    /// Joins a `route.costs` table to the face's access points. Refuses a
    /// table from another fence than the session's current one.
    pub fn new(face: &ValidFace, table: &CostTable, current: Fence) -> Result<Self, CostError> {
        if table.fence != current {
            return Err(CostError::StaleFence { table: table.fence, current });
        }
        let access_ms = face
            .access_nodes()
            .iter()
            .zip(&face.face().access)
            .map(|(&node, a)| {
                let row = table.rows.iter().find(|r| r.node == node).ok_or(CostError::MissingRow { node_id: a.node_id })?;
                Ok(row.cost.map(|c| (c.duration_s * 1000.0).round() as i64))
            })
            .collect::<Result<_, _>>()?;
        Ok(Self { fence: table.fence, access_ms })
    }

    pub fn fence(&self) -> Fence {
        self.fence
    }

    /// Milliseconds per access point, in `face().access` order; `None` where no route exists.
    pub fn access_ms(&self) -> &[Option<i64>] {
        &self.access_ms
    }

    /// The shortest walk to or from the platform, whatever the car.
    pub fn min_ms(&self) -> Option<i64> {
        self.access_ms.iter().flatten().copied().min()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CarLabel {
    /// The printed number (号車). Only for a real, agreed number.
    Number(u8),
    /// "5th car from the front" (前から5両目), counted at A.
    FromFront { nth: u8, of: u8 },
}

/// Confidence of a pick (§5.5), strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    CalibratedFused,
    GeometricOnly,
    /// A facility row names the car, but there is no geometry. Unused until a licensed source exists.
    OdptFacilityOnly,
    Uncalibrated,
}

impl Tier {
    fn rank(self) -> u8 {
        match self {
            Self::CalibratedFused => 3,
            Self::GeometricOnly => 2,
            Self::OdptFacilityOnly => 1,
            Self::Uncalibrated => 0,
        }
    }

    /// The tier of a pair is the weaker of the two sides.
    pub fn weaker(self, other: Self) -> Self {
        if other.rank() < self.rank() {
            other
        } else {
            self
        }
    }

    /// One side's tier for a formation.
    pub fn of(formation: &Formation) -> Self {
        if formation.nose_s_mm.is_none() || formation.stop_evidence.strength() == Strength::None {
            Self::Uncalibrated
        } else if formation.stop_evidence.strength() == Strength::Strong
            && formation.numbering_evidence.strength() == Strength::Strong
            && formation.numbers_front_to_back.is_some()
        {
            Self::CalibratedFused
        } else {
            Self::GeometricOnly
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PickReason {
    ShortestExit,
    StepFreeLift,
    AvoidsOutage,
    OnlyOption,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CarPick {
    pub formation_id: FormationId,
    /// Position from the front at A, from 0.
    pub k: u8,
    pub label: CarLabel,
    pub tier: Tier,
    /// Package node id at A where the traveller waits, and the offset along the axis from it.
    pub wait_node: u32,
    pub wait_offset_mm: i32,
    /// Package node id at B for the door of this car (`position.pin` after "I'm off").
    pub alight_node: u32,
    /// What remains of the walk, when the traveller is already walking to this door.
    pub walk_a_ms: i64,
    pub walk_b_ms: i64,
    pub reason: PickReason,
    /// `None` when the formation does not say. Never guessed.
    pub wheelchair_space: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CarAdvice {
    One(CarPick),
    /// Train length unknown, and the formations disagree or some have no
    /// answer: one pick per formation that has one, by car count. Each holds
    /// only for its formation, also when it is the only pick; the rest are in
    /// [`CarChoice::no_advice`].
    ByFormation(Vec<CarPick>),
    None(NoCarReason),
}

impl CarAdvice {
    /// The pick guidance walks to: the only one, or the one with the shortest A walk until the length is known.
    pub fn guidance_pick(&self) -> Option<&CarPick> {
        match self {
            Self::One(pick) => Some(pick),
            Self::ByFormation(picks) => picks.iter().min_by_key(|p| p.walk_a_ms),
            Self::None(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoCarReason {
    /// No stop position for the formation on both faces.
    Uncalibrated,
    /// No single face serves this direction.
    UnknownFace,
    /// The face has not been priced yet.
    NotPriced,
    NoStepFreeEntry,
    NoStepFreeExit,
    /// Both faces are calibrated, and no car can be reached at A and also left at B.
    /// Step-free trips report [`Self::NoStepFreeEntry`] or [`Self::NoStepFreeExit`] instead.
    NoCoveredCar,
    /// Every priced car is too far to reach before the cutoff.
    NoCatchableCar,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CalibrationFault {
    /// Both faces number the same physical car differently.
    NumberDisagreement { formation_id: FormationId, k: u8, a: u8, b: u8 },
    /// A facility row and the geometry name different cars for the same lift.
    FacilityDisagreement { formation_id: FormationId, node_id: u32, geometry: u8, facility: u8 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    A,
    B,
}

/// A facility row: the printed car an operator names for the lift or exit
/// reached from `node_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FacilityCar {
    pub side: Side,
    pub node_id: u32,
    pub formation_id: FormationId,
    pub number: u8,
}

/// One end of the ride.
#[derive(Debug, Clone, Copy)]
pub struct CarSide<'a> {
    pub face: Option<&'a ValidFace>,
    pub costs: Option<&'a SideCosts>,
    /// The session's fence now. Costs from another fence are refused.
    pub fence: Fence,
    /// The station's overlay lists a lift or escalator outage.
    pub outage: bool,
}

/// The walk under way at A: what remains of it (`hud.remaining_s`), and the
/// door it leads to, as in [`CarPick`]. It says nothing about any other door.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActiveWalk {
    pub wait_node: u32,
    pub wait_offset_mm: i32,
    pub remaining_ms: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct CarQuery<'a> {
    pub profile: Profile,
    pub a: CarSide<'a>,
    pub b: CarSide<'a>,
    /// Replaces the priced A walk of the one door it leads to.
    pub active_walk: Option<ActiveWalk>,
    /// Direction changes between A and B (§5.3).
    pub reversals: u32,
    /// Train length, when a source states it.
    pub known_cars: Option<u8>,
    pub facility: &'a [FacilityCar],
    /// `(formation, k)` a full route refused at A or B: dropped before choosing again.
    pub refused: &'a [(FormationId, u8)],
}

/// A formation the train may have, for which no car can be named.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoFormationAdvice {
    pub formation_id: FormationId,
    pub cars: u8,
    pub reason: NoCarReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CarChoice {
    pub advice: CarAdvice,
    /// Beside [`CarAdvice::ByFormation`]: the other formations the train may have, by car count.
    pub no_advice: Vec<NoFormationAdvice>,
    /// Step-free, when the pick has no wheelchair space: the nearest catchable car that has one.
    pub wheelchair_option: Option<CarPick>,
    pub faults: Vec<CalibrationFault>,
}

impl CarChoice {
    fn none(reason: NoCarReason) -> Self {
        Self { advice: CarAdvice::None(reason), no_advice: Vec::new(), wheelchair_option: None, faults: Vec::new() }
    }
}

/// `k_B = k_A`, or `cars − 1 − k_A` after an odd number of reversals.
pub fn k_at_b(k_a: u8, cars: u8, reversals: u32) -> u8 {
    if reversals % 2 == 1 {
        cars - 1 - k_a
    } else {
        k_a
    }
}

/// The formation of `face` with the id and length of `f`. Never matched by printed number (§5.3).
pub(crate) fn same_formation<'f>(face: &'f ValidFace, f: &Formation) -> Option<&'f Formation> {
    face.formation(&f.formation_id).filter(|other| other.cars == f.cars)
}

struct Walk {
    ms: i64,
    node_id: u32,
    offset_mm: i64,
}

/// Walking time along the platform strip, from an access point to a door.
pub(crate) fn strip_ms(offset_mm: i64) -> i64 {
    (offset_mm.abs() as f64 / f64::from(TimeModel::default().walk_mps)).round() as i64
}

/// `walk(k) = min over access points covering s(k) of cost(a) + |s(k) − a.s| / W`.
fn walk(face: &Face, costs: &SideCosts, formation: &Formation, k: u8) -> Option<Walk> {
    let s = formation.car_s_mm(k)?;
    face.access
        .iter()
        .zip(costs.access_ms())
        .filter(|(a, _)| a.covers(s))
        .filter_map(|(a, cost)| {
            let offset_mm = s - i64::from(a.s_mm);
            Some(Walk { ms: (*cost)? + strip_ms(offset_mm), node_id: a.node_id, offset_mm })
        })
        .min_by_key(|w| (w.ms, w.offset_mm.abs()))
}

pub(crate) fn step_free(profile: Profile) -> bool {
    matches!(profile, Profile::StepFree | Profile::Assisted)
}

#[derive(Default)]
struct Seen {
    calibrated: bool,
    /// Some car can be reached at A.
    a_cost: bool,
    /// Some car can be reached at A and left at B.
    both: bool,
}

impl Seen {
    fn merge(&mut self, other: &Self) {
        self.calibrated |= other.calibrated;
        self.a_cost |= other.a_cost;
        self.both |= other.both;
    }

    /// Why there is no pick.
    fn reason(&self, profile: Profile) -> NoCarReason {
        if !self.calibrated {
            NoCarReason::Uncalibrated
        } else if self.both {
            NoCarReason::NoCatchableCar
        } else if !step_free(profile) {
            NoCarReason::NoCoveredCar
        } else if !self.a_cost {
            NoCarReason::NoStepFreeEntry
        } else {
            NoCarReason::NoStepFreeExit
        }
    }
}

struct Candidate {
    k: u8,
    kb: u8,
    a: Walk,
    b: Walk,
}

struct FormationPick {
    pick: CarPick,
    wheelchair_option: Option<CarPick>,
    fault: Option<CalibrationFault>,
}

/// Chooses a car (§5.4): `catchable(walk_a_ms)` says whether a car whose
/// door is that far from the traveller can still be reached.
///
/// Both cost tables are checked against their fences first, whatever else is
/// missing: callers fall back to them when there is no car advice. A
/// step-free trip with no reachable node at B or A is refused next, also
/// without calibration (invariant 2).
pub fn choose_car(q: &CarQuery<'_>, catchable: impl Fn(i64) -> bool) -> Result<CarChoice, CostError> {
    for side in [&q.a, &q.b] {
        if let Some(costs) = side.costs.filter(|c| c.fence() != side.fence) {
            return Err(CostError::StaleFence { table: costs.fence(), current: side.fence });
        }
    }
    if step_free(q.profile) {
        for (side, reason) in [(&q.b, NoCarReason::NoStepFreeExit), (&q.a, NoCarReason::NoStepFreeEntry)] {
            if side.costs.is_some_and(|c| c.min_ms().is_none()) {
                return Ok(CarChoice::none(reason));
            }
        }
    }
    let (Some(face_a), Some(face_b)) = (q.a.face, q.b.face) else {
        return Ok(CarChoice::none(NoCarReason::UnknownFace));
    };
    let (Some(costs_a), Some(costs_b)) = (q.a.costs, q.b.costs) else {
        return Ok(CarChoice::none(NoCarReason::NotPriced));
    };

    let possible = |f: &&Formation| q.known_cars.is_none_or(|n| n == f.cars);
    let without_advice = |f: &Formation, reason| NoFormationAdvice { formation_id: f.formation_id.clone(), cars: f.cars, reason };

    let mut all_seen = Seen::default();
    let mut picks: Vec<FormationPick> = Vec::new();
    // A formation only B lists is as possible as one only A lists.
    let mut no_advice: Vec<NoFormationAdvice> = face_b
        .face()
        .formations
        .iter()
        .filter(possible)
        .filter(|fb| same_formation(face_a, fb).is_none())
        .map(|fb| without_advice(fb, NoCarReason::Uncalibrated))
        .collect();
    for fa in face_a.face().formations.iter().filter(possible) {
        let calibrated = same_formation(face_b, fa).map(|fb| (fb, Tier::of(fa).weaker(Tier::of(fb)))).filter(|&(_, tier)| tier != Tier::Uncalibrated);
        let Some((fb, tier)) = calibrated else {
            no_advice.push(without_advice(fa, NoCarReason::Uncalibrated));
            continue;
        };
        let mut seen = Seen { calibrated: true, ..Seen::default() };
        let side = |face: &ValidFace, costs, f, k| walk(face.face(), costs, f, k);
        let mut candidates = Vec::new();
        for k in 0..fa.cars {
            let kb = k_at_b(k, fa.cars, q.reversals);
            let (a, b) = (side(face_a, costs_a, fa, k), side(face_b, costs_b, fb, kb));
            seen.a_cost |= a.is_some();
            if q.refused.iter().any(|(id, rk)| id == &fa.formation_id && *rk == k) {
                continue;
            }
            if let (Some(mut a), Some(b)) = (a, b) {
                seen.both = true;
                if let Some(walk) = q.active_walk.filter(|w| w.wait_node == a.node_id && i64::from(w.wait_offset_mm) == a.offset_mm) {
                    a.ms = walk.remaining_ms.max(0);
                }
                if catchable(a.ms) {
                    candidates.push(Candidate { k, kb, a, b });
                }
            }
        }
        all_seen.merge(&seen);
        match pick_in_formation(q, fa, fb, tier, &candidates) {
            Some(pick) => picks.push(pick),
            None => no_advice.push(without_advice(fa, seen.reason(q.profile))),
        }
    }

    if picks.is_empty() {
        return Ok(CarChoice::none(all_seen.reason(q.profile)));
    }

    let faults = picks.iter().filter_map(|p| p.fault.clone()).collect();
    // One answer only when every formation the train may have gives it.
    let same_answer = no_advice.is_empty() && picks.windows(2).all(|w| w[0].pick.label == w[1].pick.label);
    let (advice, wheelchair_option) = if same_answer {
        let best = picks.into_iter().min_by_key(|p| p.pick.walk_a_ms).expect("picks is not empty");
        (CarAdvice::One(best.pick), best.wheelchair_option)
    } else {
        picks.sort_by(|x, y| {
            (face_a.formation(&x.pick.formation_id).map(|f| f.cars), &x.pick.formation_id)
                .cmp(&(face_a.formation(&y.pick.formation_id).map(|f| f.cars), &y.pick.formation_id))
        });
        (CarAdvice::ByFormation(picks.into_iter().map(|p| p.pick).collect()), None)
    };
    no_advice.sort_by(|x, y| (x.cars, &x.formation_id).cmp(&(y.cars, &y.formation_id)));
    Ok(CarChoice { advice, no_advice, wheelchair_option, faults })
}

/// Steps 2 to 4 of §5.4 within one formation.
fn pick_in_formation(q: &CarQuery<'_>, fa: &Formation, fb: &Formation, tier: Tier, candidates: &[Candidate]) -> Option<FormationPick> {
    let best_b = candidates.iter().map(|c| c.b.ms).min()?;
    let middle = |k: u8| (2 * i32::from(k) + 1 - i32::from(fa.cars)).abs();
    let chosen = candidates.iter().filter(|c| c.b.ms <= best_b + NEAR_TIE_MS).min_by_key(|c| (c.a.ms, middle(c.k), c.k))?;

    let reason = if candidates.len() == 1 {
        PickReason::OnlyOption
    } else if step_free(q.profile) && (q.a.outage || q.b.outage) {
        PickReason::AvoidsOutage
    } else if step_free(q.profile) {
        PickReason::StepFreeLift
    } else {
        PickReason::ShortestExit
    };
    let mut fault = None;
    let make = |c: &Candidate, fault: &mut Option<CalibrationFault>| {
        let (label, tier) = label(q, fa, fb, tier, c, fault);
        CarPick {
            formation_id: fa.formation_id.clone(),
            k: c.k,
            label,
            tier,
            wait_node: c.a.node_id,
            wait_offset_mm: c.a.offset_mm as i32,
            alight_node: c.b.node_id,
            walk_a_ms: c.a.ms,
            walk_b_ms: c.b.ms,
            reason,
            wheelchair_space: fa.has_wheelchair_space(c.k).or(fb.has_wheelchair_space(c.kb)),
        }
    };
    let pick = make(chosen, &mut fault);
    let wheelchair_option = if step_free(q.profile) && pick.wheelchair_space == Some(false) {
        candidates
            .iter()
            .filter(|c| fa.has_wheelchair_space(c.k).or(fb.has_wheelchair_space(c.kb)) == Some(true))
            .min_by_key(|c| (c.k.abs_diff(chosen.k), c.k))
            .map(|c| make(c, &mut None))
    } else {
        None
    };
    Some(FormationPick { pick, wheelchair_option, fault })
}

/// The printed number only when both faces state it with strong evidence,
/// agree on it, and no facility row contradicts it. Otherwise the position from the front.
fn label(q: &CarQuery<'_>, fa: &Formation, fb: &Formation, tier: Tier, c: &Candidate, fault: &mut Option<CalibrationFault>) -> (CarLabel, Tier) {
    let from_front = CarLabel::FromFront { nth: c.k + 1, of: fa.cars };
    if tier != Tier::CalibratedFused {
        return (from_front, tier);
    }
    let (Some(a), Some(b)) = (fa.number(c.k), fb.number(c.kb)) else {
        return (from_front, Tier::GeometricOnly);
    };
    if a != b {
        *fault = Some(CalibrationFault::NumberDisagreement { formation_id: fa.formation_id.clone(), k: c.k, a, b });
        return (from_front, Tier::GeometricOnly);
    }
    let contradicted = q.facility.iter().find(|row| {
        row.formation_id == fa.formation_id
            && row.number != a
            && match row.side {
                Side::A => row.node_id == c.a.node_id,
                Side::B => row.node_id == c.b.node_id,
            }
    });
    if let Some(row) = contradicted {
        *fault =
            Some(CalibrationFault::FacilityDisagreement { formation_id: fa.formation_id.clone(), node_id: row.node_id, geometry: a, facility: row.number });
        return (from_front, Tier::GeometricOnly);
    }
    (CarLabel::Number(a), tier)
}
