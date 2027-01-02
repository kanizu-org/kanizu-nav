//! `transit-calibration.v1` (SPEC §4.1): where trains stop on each face, how
//! their cars are numbered, and which graph nodes reach the platform strip.

use std::collections::BTreeSet;

use knz_core::routing::graph::{NodeIdx, NodeKind, ZoneIdx};
use knz_core::LoadedPackage;
use serde::{Deserialize, Serialize};

use crate::doc::{nullable, parse, CalibrationSchema, DataMode, DocError};
use crate::geom;
use crate::ids::{FaceId, FormationId, PackageSha256, RailDirection, RailwayId, StationRef};

/// Largest distance between an access node and the axis point at its `s_mm`.
pub const ACCESS_TOLERANCE_MM: f64 = 3_000.0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationDoc {
    pub schema: CalibrationSchema,
    /// The package's own `station_id`, not an ODPT station.
    pub station_id: String,
    pub package_sha256: PackageSha256,
    pub calibration_seq: u64,
    pub faces: Vec<Face>,
}

impl CalibrationDoc {
    pub fn parse(bytes: &[u8]) -> Result<Self, DocError> {
        parse(bytes)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Face {
    pub face_id: FaceId,
    pub level_id: String,
    #[serde(deserialize_with = "nullable")]
    pub platform_number: Option<String>,
    pub railway: RailwayId,
    pub station: StationRef,
    pub rail_directions: Vec<RailDirection>,
    /// Walkable centreline of the platform strip. `s` is measured along it from its first point.
    pub axis_mm: Vec<[i32; 3]>,
    /// Centreline of the track this face serves. Presentation only.
    pub track_mm: Vec<[i32; 3]>,
    pub formations: Vec<Formation>,
    pub access: Vec<AccessPoint>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Formation {
    pub formation_id: FormationId,
    pub cars: u8,
    pub car_pitch_mm: i32,
    /// Where the front of the train stops. `null` when the stop position is not known.
    #[serde(deserialize_with = "nullable")]
    pub nose_s_mm: Option<i32>,
    /// `+1` when trains leave towards larger `s`, `-1` otherwise.
    pub travel_sign: i8,
    /// Printed car numbers from the front (`k = 0`). `null` when unknown.
    #[serde(deserialize_with = "nullable")]
    pub numbers_front_to_back: Option<Vec<u8>>,
    /// `k` of cars with a wheelchair space. `null` when unknown; never guessed.
    #[serde(deserialize_with = "nullable")]
    pub wheelchair_k: Option<Vec<u8>>,
    pub stop_evidence: Evidence,
    pub numbering_evidence: Evidence,
}

impl Formation {
    /// `s(k) = nose_s − travel_sign × (k + 0.5) × car_pitch` (§5.1), in millimetres.
    /// `None` without a known stop position.
    pub fn car_s_mm(&self, k: u8) -> Option<i64> {
        let nose = i64::from(self.nose_s_mm?);
        Some(nose - i64::from(self.travel_sign) * (2 * i64::from(k) + 1) * i64::from(self.car_pitch_mm) / 2)
    }

    /// `number(k) = numbers_front_to_back[k]`.
    pub fn number(&self, k: u8) -> Option<u8> {
        self.numbers_front_to_back.as_ref()?.get(usize::from(k)).copied()
    }

    pub fn has_wheelchair_space(&self, k: u8) -> Option<bool> {
        self.wheelchair_k.as_ref().map(|w| w.contains(&k))
    }
}

impl Face {
    /// Whether any part of it is demo data, which only [`DataMode::Demo`] accepts.
    pub fn is_synthetic(&self) -> bool {
        self.formations.iter().any(|f| f.stop_evidence == Evidence::Synthetic || f.numbering_evidence == Evidence::Synthetic)
            || self.railway.is_synthetic()
            || self.station.is_synthetic()
            || self.rail_directions.iter().any(RailDirection::is_synthetic)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccessPoint {
    pub node_id: u32,
    pub s_mm: i32,
    /// The part of the strip walkable from this node without an obstacle, `[from, to]`.
    pub clear_mm: [i32; 2],
}

impl AccessPoint {
    pub fn covers(&self, s_mm: i64) -> bool {
        (i64::from(self.clear_mm[0])..=i64::from(self.clear_mm[1])).contains(&s_mm)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Evidence {
    OperatorDiagram,
    FieldSurvey,
    OdptFacility,
    GeometryOnly,
    /// Demo data. Refused outside [`DataMode::Demo`].
    Synthetic,
    Unknown,
}

/// How far a piece of evidence can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Strength {
    None,
    /// Derived from drawn geometry alone.
    Weak,
    /// Stated by a diagram, a survey or an operator row, or demo data in demo mode.
    Strong,
}

impl Evidence {
    pub fn strength(self) -> Strength {
        match self {
            Self::OperatorDiagram | Self::FieldSurvey | Self::OdptFacility | Self::Synthetic => Strength::Strong,
            Self::GeometryOnly => Strength::Weak,
            Self::Unknown => Strength::None,
        }
    }
}

/// The package a calibration is checked against: the loaded archive and the
/// SHA-256 of the exact bytes the host opened.
#[derive(Clone, Copy)]
pub struct OpenPackage<'a> {
    pub package: &'a LoadedPackage,
    pub sha256: &'a str,
}

/// Check 1 of §4.1 failed: the document belongs to another package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalibrationError {
    WrongPackage,
    WrongStation,
}

/// Why one face was rejected. The other faces stay usable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FaceFault {
    DuplicateFace,
    SyntheticEvidence,
    UnknownLevel,
    /// An axis or track with fewer than two distinct points.
    BadPolyline,
    MissingNode {
        node_id: u32,
    },
    WrongLevel {
        node_id: u32,
    },
    /// Further than 3 m from the axis at its `s_mm`, or `s_mm` off the axis.
    OffAxis {
        node_id: u32,
    },
    /// Elevators, gates and connector landings price wrongly and are unsafe places to wait.
    UnsafeWaitingNode {
        node_id: u32,
    },
    BadClearInterval {
        node_id: u32,
    },
    MixedFareZones,
    BadFormation {
        formation_id: FormationId,
    },
    BadNumbers {
        formation_id: FormationId,
    },
    BadWheelchairCars {
        formation_id: FormationId,
    },
    CarOffAxis {
        formation_id: FormationId,
        k: u8,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RejectedFace {
    pub face_id: FaceId,
    pub fault: FaceFault,
}

/// A face that passed every load-time check against its package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidFace {
    face: Face,
    nodes: Vec<NodeIdx>,
    zone: Option<ZoneIdx>,
}

impl ValidFace {
    pub fn face(&self) -> &Face {
        &self.face
    }

    /// Graph nodes of `face().access`, in the same order.
    pub fn access_nodes(&self) -> &[NodeIdx] {
        &self.nodes
    }

    /// The one fare zone every access node lies in. `None` without access points.
    pub fn zone(&self) -> Option<ZoneIdx> {
        self.zone
    }

    pub fn formation(&self, id: &FormationId) -> Option<&Formation> {
        self.face.formations.iter().find(|f| &f.formation_id == id)
    }

    pub fn serves(&self, direction: &RailDirection) -> bool {
        self.face.rail_directions.contains(direction)
    }
}

/// A calibration whose package matched. Faces that failed a check are listed, not used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calibration {
    pub station_id: String,
    pub package_sha256: PackageSha256,
    pub calibration_seq: u64,
    pub faces: Vec<ValidFace>,
    pub rejected: Vec<RejectedFace>,
}

impl Calibration {
    /// The face where trains of `railway` leave `station` towards `direction`.
    /// `None` when no face, or more than one, claims it: the face is unclear (§11).
    pub fn face_for(&self, railway: &RailwayId, station: &StationRef, direction: &RailDirection) -> Option<&ValidFace> {
        let mut matching = self.faces.iter().filter(|f| &f.face.railway == railway && &f.face.station == station && f.serves(direction));
        let face = matching.next()?;
        matching.next().is_none().then_some(face)
    }
}

/// Load-time checks 1 to 6 of §4.1.
pub fn validate(doc: CalibrationDoc, open: OpenPackage<'_>, mode: DataMode) -> Result<Calibration, CalibrationError> {
    if doc.package_sha256.as_str() != open.sha256 {
        return Err(CalibrationError::WrongPackage);
    }
    if doc.station_id != open.package.manifest().station_id {
        return Err(CalibrationError::WrongStation);
    }
    let mut faces: Vec<ValidFace> = Vec::new();
    let mut rejected = Vec::new();
    for face in doc.faces {
        let checked = if faces.iter().any(|f| f.face.face_id == face.face_id) || rejected.iter().any(|r: &RejectedFace| r.face_id == face.face_id) {
            Err(FaceFault::DuplicateFace)
        } else {
            check_face(&face, open.package, mode)
        };
        match checked {
            Ok((nodes, zone)) => faces.push(ValidFace { face, nodes, zone }),
            Err(fault) => rejected.push(RejectedFace { face_id: face.face_id, fault }),
        }
    }
    Ok(Calibration { station_id: doc.station_id, package_sha256: doc.package_sha256, calibration_seq: doc.calibration_seq, faces, rejected })
}

fn check_face(face: &Face, package: &LoadedPackage, mode: DataMode) -> Result<(Vec<NodeIdx>, Option<ZoneIdx>), FaceFault> {
    if face.is_synthetic() && mode != DataMode::Demo {
        return Err(FaceFault::SyntheticEvidence);
    }
    let axis_len = geom::length(&face.axis_mm);
    if axis_len <= 0.0 || geom::length(&face.track_mm) <= 0.0 {
        return Err(FaceFault::BadPolyline);
    }
    let level = package.levels().index_of(&face.level_id).ok_or(FaceFault::UnknownLevel)?;
    let graph = package.graph();

    let mut nodes = Vec::with_capacity(face.access.len());
    let mut zone = None;
    for a in &face.access {
        let node_id = a.node_id;
        let node = graph.node_index(node_id).ok_or(FaceFault::MissingNode { node_id })?;
        if graph.node_level(node) != level {
            return Err(FaceFault::WrongLevel { node_id });
        }
        if matches!(graph.node_kind(node), NodeKind::Elevator | NodeKind::Gate | NodeKind::Landing) {
            return Err(FaceFault::UnsafeWaitingNode { node_id });
        }
        if !(a.clear_mm[0] <= a.s_mm && a.s_mm <= a.clear_mm[1]) {
            return Err(FaceFault::BadClearInterval { node_id });
        }
        let s = f64::from(a.s_mm);
        let on_axis = (0.0..=axis_len).contains(&s)
            && geom::point_at(&face.axis_mm, s).is_some_and(|p| geom::distance(p, graph.node_xyz(node).map(|m| f64::from(m) * 1000.0)) <= ACCESS_TOLERANCE_MM);
        if !on_axis {
            return Err(FaceFault::OffAxis { node_id });
        }
        if zone.is_some_and(|z| z != graph.node_zone(node)) {
            return Err(FaceFault::MixedFareZones);
        }
        zone = Some(graph.node_zone(node));
        nodes.push(node);
    }

    let mut ids = BTreeSet::new();
    for f in &face.formations {
        let formation_id = || f.formation_id.clone();
        if f.cars == 0 || f.car_pitch_mm <= 0 || !matches!(f.travel_sign, -1 | 1) || !ids.insert(&f.formation_id) {
            return Err(FaceFault::BadFormation { formation_id: formation_id() });
        }
        if let Some(numbers) = &f.numbers_front_to_back {
            let distinct: BTreeSet<_> = numbers.iter().collect();
            if numbers.len() != usize::from(f.cars) || distinct.len() != numbers.len() || numbers.contains(&0) {
                return Err(FaceFault::BadNumbers { formation_id: formation_id() });
            }
        }
        if let Some(wheelchair) = &f.wheelchair_k {
            let distinct: BTreeSet<_> = wheelchair.iter().collect();
            if wheelchair.iter().any(|&k| k >= f.cars) || distinct.len() != wheelchair.len() {
                return Err(FaceFault::BadWheelchairCars { formation_id: formation_id() });
            }
        }
        for k in 0..f.cars {
            if f.car_s_mm(k).is_some_and(|s| !(0.0..=axis_len).contains(&(s as f64))) {
                return Err(FaceFault::CarOffAxis { formation_id: formation_id(), k });
            }
        }
    }
    Ok((nodes, zone))
}
