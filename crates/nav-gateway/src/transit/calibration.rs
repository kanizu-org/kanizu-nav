//! The gateway's check of an uploaded `transit-calibration.v1` (SPEC §4.1).
//!
//! The checks are `knz-transit`'s own, run on the package the document names.
//! A client drops a face that fails one and keeps the rest; here one bad face
//! refuses the document, because an operator is there to correct it.

use std::collections::BTreeSet;

use knz_transit::calibration::{validate, CalibrationError, FaceFault, OpenPackage, RejectedFace, ValidFace};
use knz_transit::ids::{FaceId, FormationId, RailDirection, RailwayId, StationRef};
use knz_transit::{Calibration, CalibrationDoc, DataMode, Tier};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::model::{CalibrationStatus, SavedCalibration};
use crate::package::StationPackage;
use crate::signing::{canonical_json, verify_in, CatalogSigner, SigningDomain, SigningError, TrustedKeys, VerifyError};

/// The largest integer a browser reads exactly. It has to, to check the signature.
pub const MAX_SEQ: u64 = (1 << 53) - 1;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CalibrationRefusal {
    /// Not the format: a fraction, an unknown or missing field, a wrong `schema`.
    #[error("not a transit-calibration.v1 document: {0}")]
    Document(String),
    #[error("the calibration is for another station")]
    WrongStation,
    #[error("the calibration is for another package")]
    WrongPackage,
    #[error("{} of the calibration's faces failed a check", .0.len())]
    Faces(Vec<RejectedFace>),
}

impl CalibrationRefusal {
    /// The faces at fault and why, for the operator who has to correct them.
    pub fn detail(&self) -> Option<Value> {
        match self {
            Self::Faces(rejected) => Some(json!({ "rejected": rejected.iter().map(rejected_json).collect::<Vec<_>>() })),
            _ => None,
        }
    }
}

fn rejected_json(rejected: &RejectedFace) -> Value {
    let (fault, at) = match &rejected.fault {
        FaceFault::DuplicateFace => ("duplicate_face", json!({})),
        FaceFault::SyntheticEvidence => ("synthetic_evidence", json!({})),
        FaceFault::UnknownLevel => ("unknown_level", json!({})),
        FaceFault::BadPolyline => ("bad_polyline", json!({})),
        FaceFault::MissingNode { node_id } => ("missing_node", json!({ "node_id": node_id })),
        FaceFault::WrongLevel { node_id } => ("wrong_level", json!({ "node_id": node_id })),
        FaceFault::OffAxis { node_id } => ("off_axis", json!({ "node_id": node_id })),
        FaceFault::UnsafeWaitingNode { node_id } => ("unsafe_waiting_node", json!({ "node_id": node_id })),
        FaceFault::BadClearInterval { node_id } => ("bad_clear_interval", json!({ "node_id": node_id })),
        FaceFault::MixedFareZones => ("mixed_fare_zones", json!({})),
        FaceFault::BadFormation { formation_id } => ("bad_formation", json!({ "formation_id": formation_id })),
        FaceFault::BadNumbers { formation_id } => ("bad_numbers", json!({ "formation_id": formation_id })),
        FaceFault::BadWheelchairCars { formation_id } => ("bad_wheelchair_cars", json!({ "formation_id": formation_id })),
        FaceFault::CarOffAxis { formation_id, k } => ("car_off_axis", json!({ "formation_id": formation_id, "k": k })),
    };
    let mut row = at;
    row["face_id"] = json!(rejected.face_id);
    row["fault"] = json!(fault);
    row
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FormationSummary {
    pub formation_id: FormationId,
    pub cars: u8,
    pub tier: Tier,
    /// Cars that some access point reaches along the platform. The others get no advice.
    pub reachable_cars: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FaceSummary {
    pub face_id: FaceId,
    pub level_id: String,
    pub platform_number: Option<String>,
    pub railway: RailwayId,
    pub station: StationRef,
    pub rail_directions: Vec<RailDirection>,
    /// The strongest tier a client can give a car on this face.
    pub tier: Tier,
    pub formations: Vec<FormationSummary>,
}

/// What a reviewer needs to know about a calibration that passed every check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CalibrationSummary {
    /// The strongest tier of any face.
    pub tier: Tier,
    /// Whether a client can name a car at this station, at least sometimes.
    pub car_advice: bool,
    pub faces: Vec<FaceSummary>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedCalibration {
    /// The canonical JSON, which is what gets signed.
    pub document: String,
    pub summary: CalibrationSummary,
}

/// Reads an upload strictly, whatever package it is for.
pub fn parse(bytes: &[u8]) -> Result<CalibrationDoc, CalibrationRefusal> {
    let refuse = |why: String| Err(CalibrationRefusal::Document(why));
    let doc = CalibrationDoc::parse(bytes).map_err(|e| CalibrationRefusal::Document(e.to_string()))?;
    if doc.calibration_seq > MAX_SEQ {
        return refuse(format!("calibration_seq is over {MAX_SEQ}"));
    }
    // Two rules of the JSON schema that the types do not hold.
    for face in &doc.faces {
        if face.platform_number.as_deref() == Some("") {
            return refuse(format!("platform_number of face `{}` is empty; an unknown one is null", face.face_id));
        }
        if face.rail_directions.iter().collect::<BTreeSet<_>>().len() != face.rail_directions.len() {
            return refuse(format!("face `{}` names a rail direction twice", face.face_id));
        }
    }
    Ok(doc)
}

/// Refuses demo data outside a demo, which needs no package to tell.
pub fn admit(doc: CalibrationDoc, mode: DataMode) -> Result<CalibrationDoc, CalibrationRefusal> {
    let synthetic = doc.faces.iter().filter(|face| mode != DataMode::Demo && face.is_synthetic());
    let rejected: Vec<_> = synthetic.map(|face| RejectedFace { face_id: face.face_id.clone(), fault: FaceFault::SyntheticEvidence }).collect();
    if rejected.is_empty() {
        Ok(doc)
    } else {
        Err(CalibrationRefusal::Faces(rejected))
    }
}

/// Whether a signed file holds demo data that this gateway must not show. Its
/// signature does not say: a demo may have shared the key. What does not parse
/// guides nobody, as clients read it with the same parser.
pub fn is_withheld(envelope: &[u8], mode: DataMode) -> bool {
    #[derive(Deserialize)]
    struct Envelope {
        transit: CalibrationDoc,
    }
    mode != DataMode::Demo && serde_json::from_slice::<Envelope>(envelope).is_ok_and(|signed| admit(signed.transit, mode).is_err())
}

/// The calibration released last for a package, as the snapshot store
/// remembers it. Either the store or the repository may be the only one that
/// survives a restart, or be restored from a backup. Signed, since the gateway
/// signs the document in it again for clients.
#[derive(Debug, Serialize, Deserialize)]
pub struct CalibrationRecord {
    #[serde(flatten)]
    calibration: SavedCalibration,
    document: String,
}

impl CalibrationRecord {
    pub fn write(calibration: &SavedCalibration, signer: &CatalogSigner) -> Result<Vec<u8>, SigningError> {
        let record = Self { calibration: calibration.clone(), document: calibration.document.clone() };
        signer.sign_in(SigningDomain::CalibrationRecord, &serde_json::to_value(record).expect("record serialises"))
    }

    /// Malformed, too, unless it is a record of a release of `package_sha256`
    /// and its parts agree.
    pub fn read(bytes: &[u8], package_sha256: &str, trusted: &TrustedKeys) -> Result<SavedCalibration, VerifyError> {
        let record = verify_in(SigningDomain::CalibrationRecord, bytes, trusted)?;
        Self::released(record).filter(|saved| saved.id.package_sha256 == package_sha256).ok_or(VerifyError::Malformed)
    }

    fn released(record: Value) -> Option<SavedCalibration> {
        let Self { calibration, document } = serde_json::from_value(record).ok()?;
        let doc = parse(document.as_bytes()).ok()?;
        let id = &calibration.id;
        let agrees = (doc.station_id.as_str(), doc.package_sha256.as_str(), doc.calibration_seq) == (&id.station_id, &id.package_sha256, id.calibration_seq);
        let was_released = matches!(calibration.status, CalibrationStatus::Published | CalibrationStatus::Withdrawn) && calibration.released().is_some();
        (agrees && was_released).then_some(SavedCalibration { document, ..calibration })
    }
}

/// Runs every load-time check against `package`, the one the document names.
pub fn check(doc: CalibrationDoc, package: &StationPackage, mode: DataMode) -> Result<CheckedCalibration, CalibrationRefusal> {
    let value = serde_json::to_value(&doc).expect("calibration types serialise");
    let document = canonical_json(&value).map_err(|e| CalibrationRefusal::Document(e.to_string()))?;
    let calibration = validate(doc, OpenPackage { package: &package.pkg, sha256: &package.sha256 }, mode).map_err(|error| match error {
        CalibrationError::WrongPackage => CalibrationRefusal::WrongPackage,
        CalibrationError::WrongStation => CalibrationRefusal::WrongStation,
    })?;
    if !calibration.rejected.is_empty() {
        return Err(CalibrationRefusal::Faces(calibration.rejected));
    }
    Ok(CheckedCalibration { document: String::from_utf8(document).expect("JSON is UTF-8"), summary: summarise(&calibration) })
}

fn gives_advice(tier: Tier) -> bool {
    matches!(tier, Tier::CalibratedFused | Tier::GeometricOnly)
}

fn strongest(tiers: impl Iterator<Item = Tier>) -> Tier {
    // `weaker` returns its receiver unless the other is weaker.
    tiers.fold(Tier::Uncalibrated, |best, tier| if best.weaker(tier) == best { tier } else { best })
}

fn summarise(calibration: &Calibration) -> CalibrationSummary {
    let mut warnings = Vec::new();
    if calibration.faces.is_empty() {
        warnings.push("the calibration has no faces".to_owned());
    }
    let faces: Vec<FaceSummary> = calibration.faces.iter().map(|face| summarise_face(calibration, face, &mut warnings)).collect();
    let tier = strongest(faces.iter().map(|face| face.tier));
    CalibrationSummary { tier, car_advice: gives_advice(tier), faces, warnings }
}

fn summarise_face(calibration: &Calibration, valid: &ValidFace, warnings: &mut Vec<String>) -> FaceSummary {
    let face = valid.face();
    let id = &face.face_id;
    let unclear: Vec<&RailDirection> =
        face.rail_directions.iter().filter(|direction| calibration.face_for(&face.railway, &face.station, direction).is_none()).collect();
    for direction in &unclear {
        warnings.push(format!("face `{id}`: another face serves `{direction}` too, so neither gives car advice for it"));
    }
    if face.rail_directions.is_empty() {
        warnings.push(format!("face `{id}`: no rail direction, so no train is matched to it"));
    }
    if face.formations.is_empty() {
        warnings.push(format!("face `{id}`: no formation, so no car advice"));
    }

    let formations: Vec<FormationSummary> = face
        .formations
        .iter()
        .map(|formation| {
            let named = format!("face `{id}`, formation `{}`", formation.formation_id);
            let stands_at = |k| formation.car_s_mm(k).is_some_and(|s| face.access.iter().any(|access| access.covers(s)));
            let reachable_cars = (0..formation.cars).filter(|&k| stands_at(k)).count();
            let mut tier = Tier::of(formation);
            if tier == Tier::Uncalibrated {
                warnings.push(format!("{named}: the stop position is not known, so no car advice"));
            } else if reachable_cars == 0 {
                tier = Tier::Uncalibrated;
                warnings.push(format!("{named}: no access point reaches any car, so no car advice"));
            } else {
                if tier == Tier::GeometricOnly {
                    warnings.push(format!("{named}: cars are counted from the front, because the stop position or the numbering is not confirmed"));
                }
                if reachable_cars < usize::from(formation.cars) {
                    warnings.push(format!("{named}: access points reach {reachable_cars} of {} cars", formation.cars));
                }
                if formation.wheelchair_k.is_none() {
                    warnings.push(format!("{named}: wheelchair spaces are not known"));
                }
            }
            FormationSummary { formation_id: formation.formation_id.clone(), cars: formation.cars, tier, reachable_cars }
        })
        .collect();

    // A face that no train can be matched to never gets to name a car.
    let tier = if unclear.len() == face.rail_directions.len() { Tier::Uncalibrated } else { strongest(formations.iter().map(|f| f.tier)) };
    FaceSummary {
        face_id: id.clone(),
        level_id: face.level_id.clone(),
        platform_number: face.platform_number.clone(),
        railway: face.railway.clone(),
        station: face.station.clone(),
        rail_directions: face.rail_directions.clone(),
        tier,
        formations,
    }
}
