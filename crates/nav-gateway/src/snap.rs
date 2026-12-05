//! Floor- and fare-zone-locked spatial snap (ADR-04).
//!
//! A legacy upstream record with metre-rounded coordinates cannot be trusted
//! to land in the right shop or on the right side of a wall. It is moved onto
//! the nearest canonical point of the package instead, under two locks that
//! are never relaxed:
//!
//! - **Floor.** Candidates come only from the record's own floor. Stacked
//!   floors share their plan coordinates, so the nearest point in the plane
//!   is routinely one storey up or down; taking it would send a traveller to
//!   the wrong level.
//! - **Fare side** (`rflag`). A record inside the paid area never snaps to a
//!   point outside the gates, nor the reverse: the two can be a metre apart
//!   and a ticket apart.
//!
//! When nothing satisfies both locks within reach, the record does not snap
//! at all. A flagged approximate position beats a confident wrong one.

use serde::{Deserialize, Serialize};

/// Which side of the fare gates an upstream record says it is on
/// (the `rflag` table of contract §3.6, decoded).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FareLock {
    Unpaid,
    /// Paid, in whichever paid zone.
    Paid,
    /// Paid, in this `fare_zone_id` of the package.
    PaidZone(String),
    /// A gate or boundary, reachable from either side — or no flag at all.
    Either,
}

/// A canonical point of the package a record may snap to.
#[derive(Debug, Clone, PartialEq)]
pub struct SnapTarget {
    /// `node:<id>` for a walking-graph node, the unit or POI id otherwise.
    pub id: String,
    /// The graph node a route to this target ends at.
    pub node_id: u32,
    /// Floor group: levels drawn from the same floor mesh share one.
    pub floor: u16,
    pub level_id: String,
    pub east_m: f64,
    pub north_m: f64,
    /// `None` outside the gates, the zone name inside them.
    pub fare_zone: Option<String>,
    /// A fare gate: on the boundary, so it satisfies either side's lock.
    pub boundary: bool,
}

impl FareLock {
    fn admits(&self, target: &SnapTarget) -> bool {
        if target.boundary {
            return true;
        }
        match self {
            Self::Either => true,
            Self::Unpaid => target.fare_zone.is_none(),
            Self::Paid => target.fare_zone.is_some(),
            Self::PaidZone(zone) => target.fare_zone.as_deref() == Some(zone.as_str()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnapHit {
    /// Index into the target slice.
    pub target: usize,
    pub distance_m: f64,
}

/// The nearest target on `floor` that `fare` admits, no farther than
/// `max_distance_m`. Ties go to the earlier target, so the answer does not
/// depend on float noise in the search order.
pub fn nearest(targets: &[SnapTarget], [east, north]: [f64; 2], floor: u16, fare: &FareLock, max_distance_m: f64) -> Option<SnapHit> {
    let mut best: Option<SnapHit> = None;
    for (index, target) in targets.iter().enumerate() {
        if target.floor != floor || !fare.admits(target) {
            continue;
        }
        let distance_m = (target.east_m - east).hypot(target.north_m - north);
        if distance_m <= max_distance_m && best.is_none_or(|hit| distance_m < hit.distance_m) {
            best = Some(SnapHit { target: index, distance_m });
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(id: &str, floor: u16, east_m: f64, north_m: f64, fare_zone: Option<&str>) -> SnapTarget {
        SnapTarget {
            id: id.into(),
            node_id: 0,
            floor,
            level_id: format!("level-{floor}"),
            east_m,
            north_m,
            fare_zone: fare_zone.map(str::to_owned),
            boundary: false,
        }
    }

    /// Two storeys with the same plan, plus a paid concourse on the upper one.
    fn station() -> Vec<SnapTarget> {
        vec![
            target("1f-west", 0, 0.0, 0.0, None),
            target("1f-mid", 0, 40.0, 0.0, None),
            target("2f-west", 1, 0.0, 0.0, None),
            target("2f-far", 1, 90.0, 0.0, None),
            target("2f-platform", 1, 41.0, 0.0, Some("zone-a")),
            SnapTarget { boundary: true, ..target("2f-gate", 1, 44.0, 0.0, None) },
        ]
    }

    #[test]
    fn never_crosses_floors_even_when_another_floor_is_closer() {
        let targets = station();
        // Directly above `1f-mid`; the only unpaid 2F targets are 39 m and 51 m away.
        let hit = nearest(&targets, [39.0, 0.0], 1, &FareLock::Unpaid, 100.0).unwrap();
        assert!(matches!(targets[hit.target].id.as_str(), "2f-west" | "2f-gate"), "{}", targets[hit.target].id);
        assert_eq!(targets[hit.target].floor, 1);
        // Exhaustively: whatever the query, the hit is on the query's floor.
        for floor in [0, 1] {
            for step in 0..200 {
                let at = [f64::from(step) * 0.5 - 5.0, f64::from(step % 7) - 3.0];
                if let Some(hit) = nearest(&targets, at, floor, &FareLock::Either, 1_000.0) {
                    assert_eq!(targets[hit.target].floor, floor, "query {at:?} on floor {floor}");
                }
            }
        }
    }

    #[test]
    fn a_floor_with_nothing_in_reach_does_not_borrow_from_another() {
        let targets = station();
        assert_eq!(nearest(&targets, [40.0, 0.0], 2, &FareLock::Either, 1_000.0), None, "no targets on floor 2 at all");
        assert_eq!(nearest(&targets, [200.0, 0.0], 0, &FareLock::Either, 15.0), None, "1F targets exist but are out of reach");
    }

    #[test]
    fn fare_lock_keeps_each_side_of_the_gates() {
        let targets = station();
        let id = |hit: Option<SnapHit>| hit.map(|h| targets[h.target].id.clone());
        // 0.5 m from the paid platform node, 3.5 m from the gate.
        assert_eq!(id(nearest(&targets, [40.5, 0.0], 1, &FareLock::Paid, 50.0)).as_deref(), Some("2f-platform"));
        assert_eq!(id(nearest(&targets, [40.5, 0.0], 1, &FareLock::Unpaid, 50.0)).as_deref(), Some("2f-gate"), "the gate is on the boundary");
        assert_eq!(id(nearest(&targets, [40.5, 0.0], 1, &FareLock::PaidZone("zone-a".into()), 50.0)).as_deref(), Some("2f-platform"));
        assert_eq!(id(nearest(&targets, [40.5, 0.0], 1, &FareLock::PaidZone("zone-b".into()), 50.0)).as_deref(), Some("2f-gate"));
        assert_eq!(id(nearest(&targets, [40.5, 0.0], 1, &FareLock::Either, 50.0)).as_deref(), Some("2f-platform"));
        // An unpaid record next to the platform, with the gate out of reach, stays put.
        assert_eq!(nearest(&targets, [40.5, 0.0], 1, &FareLock::Unpaid, 2.0), None);
    }
}
