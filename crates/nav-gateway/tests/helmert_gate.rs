//! ADR-04: no alignment whose RMS residual reaches 1.0 m is ever saved or
//! published. The gate is enforced at the solver, at save, again at publish
//! (re-solved from the control points) and in the schema.

mod common;

use common::{Harness, Options, SAKURAMACHI_CENTRAL};
use nav_gateway::clock::Clock;
use nav_gateway::helmert::{HelmertParams, RMS_GATE_M};
use nav_gateway::model::ControlPoint;
use nav_gateway::repo::{NewAlignment, RepoError};
use serde_json::{json, Value};

fn with_outlier(h: &Harness) -> Vec<ControlPoint> {
    let mut points = h.station(SAKURAMACHI_CENTRAL).control_points.clone();
    let outlier = points.iter_mut().find(|point| !point.enabled).expect("the demo station keeps one excluded point");
    outlier.enabled = true;
    points
}

async fn etags(h: &Harness) -> Vec<String> {
    let mut etags = Vec::new();
    for path in ["/cdn/catalog.json", "/cdn/stations/sakuramachi-central/directory.json"] {
        etags.push(h.get(path).await.header("etag").to_owned());
    }
    etags
}

#[tokio::test]
async fn a_passing_alignment_reports_parameters_and_residuals() {
    let h = Harness::start().await;
    let view = h.admin("GET", "/stations/sakuramachi-central/alignment", None).await.json();
    let (saved, report) = (&view["saved"], &view["report"]);
    assert_eq!((&saved["version"], &saved["saved_by"]), (&Value::from(1), &Value::from("mika")));
    assert_eq!((&report["passes_gate"], &report["gate_m"], &report["used_points"]), (&Value::Bool(true), &Value::from(RMS_GATE_M), &Value::from(7)));
    let rms = report["rms_m"].as_f64().unwrap();
    assert!(rms > 0.0 && rms < 0.5, "{rms}");

    // The solve recovers the drawing error the feed was generated with.
    let truth = h.station(SAKURAMACHI_CENTRAL).drawing;
    let params = &report["params"];
    assert!((params["tx_m"].as_f64().unwrap() - truth.tx_m).abs() < 0.5 && (params["ty_m"].as_f64().unwrap() - truth.ty_m).abs() < 0.5, "{params}");
    assert!((params["scale"].as_f64().unwrap() - truth.scale).abs() < 0.01);
    assert!((report["rotation_deg"].as_f64().unwrap() - truth.rotation_rad.to_degrees()).abs() < 0.3);

    // One residual per control point, the excluded one included and visibly off.
    let points = report["points"].as_array().unwrap();
    assert_eq!(points.len(), 8);
    for point in points {
        let residual = point["residual"]["norm_m"].as_f64().unwrap();
        assert_eq!(point["enabled"] == true, residual < 1.0, "{point}");
    }
}

#[tokio::test]
async fn an_alignment_at_or_over_the_gate_is_never_saved() {
    let h = Harness::start().await;
    let points = with_outlier(&h);

    // Testing is allowed, and tells the operator exactly why it fails.
    let tested = h.admin("POST", "/stations/sakuramachi-central/alignment/test", Some(json!({ "control_points": points }))).await;
    assert_eq!(tested.status, 200, "{}", tested.text());
    let report = tested.json();
    assert_eq!(report["passes_gate"], false);
    assert!(report["rms_m"].as_f64().unwrap() >= RMS_GATE_M);
    assert_eq!(report["points"].as_array().unwrap().len(), 8);

    // Saving is refused, with the same report attached.
    let refused = h.admin("PUT", "/stations/sakuramachi-central/alignment", Some(json!({ "control_points": points }))).await;
    assert_eq!((refused.status, refused.error_code().as_str()), (422, "alignment_gate_failed"), "{}", refused.text());
    assert_eq!(refused.json()["error"]["detail"]["report"]["passes_gate"], false);

    // Nothing changed, and the attempt is on record.
    let view = h.admin("GET", "/stations/sakuramachi-central/alignment", None).await.json();
    assert_eq!(view["saved"]["version"], 1);
    assert_eq!(view["report"]["passes_gate"], true);
    let audit = h.audit("?action=alignment").await;
    assert_eq!((&audit[0]["action"], &audit[0]["actor"]), (&Value::from("alignment.rejected"), &Value::from("mika")));
    assert!(audit[0]["detail"]["rms_mm"].as_i64().unwrap() >= 1_000);

    // Too few points to solve at all is refused too.
    let two: Vec<&ControlPoint> = points.iter().take(2).collect();
    let unsolvable = h.admin("PUT", "/stations/sakuramachi-central/alignment", Some(json!({ "control_points": two }))).await;
    assert_eq!((unsolvable.status, unsolvable.error_code().as_str()), (422, "invalid_request"));

    // Dropping the bad point again saves version 2.
    let good = h.station(SAKURAMACHI_CENTRAL).control_points.clone();
    let saved = h.admin("PUT", "/stations/sakuramachi-central/alignment", Some(json!({ "control_points": good }))).await;
    assert_eq!(saved.status, 200, "{}", saved.text());
    assert_eq!(saved.json()["saved"]["version"], 2);
}

#[tokio::test]
async fn the_repository_itself_refuses_a_failing_alignment() {
    let h = Harness::start().await;
    let at_gate = NewAlignment {
        station_id: SAKURAMACHI_CENTRAL.to_owned(),
        control_points: h.station(SAKURAMACHI_CENTRAL).control_points.clone(),
        params: HelmertParams::IDENTITY,
        rms_m: RMS_GATE_M,
        max_residual_m: 1.5,
        saved_at_ms: h.clock.now_ms(),
        saved_by: "mika".to_owned(),
    };
    assert!(
        matches!(h.repo.save_alignment(at_gate.clone()).await, Err(RepoError::AlignmentFailsGate { .. })),
        "exactly 1.0 m does not pass: the gate is strict"
    );
    assert!(matches!(h.repo.save_alignment(NewAlignment { rms_m: f64::NAN, ..at_gate.clone() }).await, Err(RepoError::AlignmentFailsGate { .. })));
    assert!(h.repo.save_alignment(NewAlignment { rms_m: 0.999, ..at_gate }).await.is_ok());
}

/// The stored figures are not trusted. A row that claims to pass — written
/// around the API, or left over from a looser build — is solved again at
/// publish time and refused.
#[tokio::test]
async fn publish_re_solves_and_refuses_a_forged_alignment() {
    let h = Harness::start().await;
    let before = etags(&h).await;
    let forged = NewAlignment {
        station_id: SAKURAMACHI_CENTRAL.to_owned(),
        control_points: with_outlier(&h),
        params: HelmertParams::IDENTITY,
        rms_m: 0.10,
        max_residual_m: 0.15,
        saved_at_ms: h.clock.now_ms(),
        saved_by: "somebody-with-database-access".to_owned(),
    };
    h.repo.save_alignment(forged).await.expect("the row itself looks fine");

    let refused = h.admin("POST", "/stations/sakuramachi-central/publish", None).await;
    assert_eq!((refused.status, refused.error_code().as_str()), (422, "alignment_gate_failed"), "{}", refused.text());
    assert!(refused.json()["error"]["detail"]["report"]["rms_m"].as_f64().unwrap() >= RMS_GATE_M);

    assert_eq!(etags(&h).await, before, "a refused publish writes nothing");
    let audit = h.audit("?station_id=sakuramachi-central&action=publish").await;
    assert_eq!((&audit[0]["action"], &audit[0]["detail"]["code"]), (&Value::from("publish.refused"), &Value::from("alignment_gate_failed")));
    assert!(audit[0]["detail"]["rms_mm"].as_i64().unwrap() >= 1_000);
    // The station stays on its last good publication.
    let stations = h.admin("GET", "/stations", None).await.json();
    assert_eq!(stations["catalog"]["signature_valid"], true);
}

#[tokio::test]
async fn a_station_without_an_alignment_cannot_publish() {
    let h = Harness::start_with(Options { roll_out: false, ..Options::default() }).await;
    let package = h.station(SAKURAMACHI_CENTRAL).package.clone();
    let uploaded = h
        .request(
            "PUT",
            "/api/admin/stations/sakuramachi-central/package",
            &[("authorization", &format!("Bearer {}", common::TOKEN))],
            Some(("application/octet-stream", package)),
        )
        .await;
    assert_eq!(uploaded.status, 200, "{}", uploaded.text());

    let refused = h.admin("POST", "/stations/sakuramachi-central/publish", None).await;
    assert_eq!((refused.status, refused.error_code().as_str()), (409, "no_alignment"), "{}", refused.text());
    assert_eq!(h.get("/cdn/stations/sakuramachi-central/directory.json").await.status, 404);
    assert_eq!(h.get("/cdn/catalog.json").await.status, 404);

    // A package for another station cannot be uploaded under this id.
    let wrong = h
        .request(
            "PUT",
            "/api/admin/stations/sakuramachi-central/package",
            &[("authorization", &format!("Bearer {}", common::TOKEN))],
            Some(("application/octet-stream", h.station(common::AOBA_NORTH).package.clone())),
        )
        .await;
    assert_eq!((wrong.status, wrong.error_code().as_str()), (422, "package_refused"));
    let garbage = h
        .request(
            "PUT",
            "/api/admin/stations/sakuramachi-central/package",
            &[("authorization", &format!("Bearer {}", common::TOKEN))],
            Some(("application/octet-stream", b"not a zip".to_vec())),
        )
        .await;
    assert_eq!((garbage.status, garbage.error_code().as_str()), (422, "package_refused"));
}
