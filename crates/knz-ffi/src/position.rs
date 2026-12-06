//! `position.*` methods: the tiered positioning engine (ADR-05) behind the
//! same JSON bridge as routing. Every input carries the platform's
//! `timestamp_ms`; every estimate carries the session fence and a sequence
//! number so a host can drop stale ones.

use knz_core::guidance::tracker::RouteTracker;
use knz_core::guidance::GuidedRoute;
use knz_core::session::NavSession;
use knz_position::radio::{BeaconSpec, BleScan, RttAccessPoint, RttScan};
use knz_position::{AnchorRegistry, BaroSample, PdrStep, PositionEngine, PositionError, PositionEstimate, RadioObservation, ScrubTarget, Tier};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{parse, progress_json, to_value, ApiError, Location};

/// The session's active guidance: every fresh estimate advances its tracker.
pub(crate) struct Guidance<'a> {
    pub route: &'a GuidedRoute,
    pub tracker: &'a mut RouteTracker,
}

impl From<PositionError> for ApiError {
    fn from(error: PositionError) -> Self {
        Self::new(error.code(), error.to_string())
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PinCall {
    at: Location,
    timestamp_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuickPickCall {
    poi_id: Option<String>,
    node_id: Option<u32>,
    timestamp_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScanCall {
    /// What the QR code or NFC tag held, verbatim.
    payload: String,
    timestamp_ms: i64,
    /// The phone's pressure at the sign, when the host has one to hand.
    pressure_hpa: Option<f32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ScrubCall {
    step_index: Option<usize>,
    progress_m: Option<f64>,
    timestamp_ms: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SetFloorCall {
    level_id: String,
    timestamp_ms: i64,
    pressure_hpa: Option<f32>,
}

/// One batch of sensor input, applied in timestamp order.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct SensorsCall {
    #[serde(default)]
    baro: Vec<BaroSample>,
    #[serde(default)]
    steps: Vec<PdrStep>,
    #[serde(default)]
    radio: Vec<RadioObservation>,
}

/// `{estimate}`, plus `route_progress` (as `track.update` returns it) when
/// guidance is active and the call produced a new estimate (`seq` past
/// `prev_seq`, the latest before the call). An input the engine dropped hands
/// back the previous estimate, which the tracker has already seen. A Tier 0
/// fix is the traveller saying where they are, so the tracker restarts from
/// it instead of refusing a jump backwards.
fn estimate_json(nav: &NavSession, guidance: &mut Option<Guidance>, estimate: Option<PositionEstimate>, prev_seq: Option<u64>) -> Value {
    let mut out = json!({ "estimate": estimate.as_ref().map(to_value) });
    let fresh = estimate.as_ref().filter(|e| prev_seq.is_none_or(|prev| e.seq > prev));
    if let (Some(estimate), Some(g)) = (fresh, guidance) {
        if matches!(estimate.tier, Tier::Manual | Tier::Anchor) {
            g.tracker.reset();
        }
        out["route_progress"] = progress_json(nav, g.route, g.tracker, estimate.to_tracker_observation());
    }
    out
}

/// Dispatches one `position.*` method.
///
/// Every result holding a fresh `estimate` also holds `route_progress` while
/// guidance is active (see `track.update`).
///
/// | Method | Payload | Result |
/// |---|---|---|
/// | `position.pin` | `{at: location, timestamp_ms}` | `{estimate}` (Tier 0, snapped on the chosen floor) |
/// | `position.quick_picks` | — | `{picks: [{kind, poi_id, node_id, level_id, …}]}` |
/// | `position.quick_pick` | `{poi_id \| node_id, timestamp_ms}` | `{estimate}` |
/// | `position.anchors.set` | `[{anchor_id, node_id?, unit_id?, poi_id?, external_codes?, level_id?, lon?, lat?, facing_deg?}]` | `{anchors}` |
/// | `position.scan_anchor` | `{payload, timestamp_ms, pressure_hpa?}` | `{anchor, estimate}` (position + floor lock + barometer calibration) |
/// | `position.scrub` | `{step_index \| progress_m, timestamp_ms}` | `{estimate}` along the active guidance |
/// | `position.sensors` | `{baro?: [{timestamp_ms, pressure_hpa}], steps?: [{timestamp_ms, step_length_m, heading_deg, heading_accuracy_deg?, yaw_rel_deg?, pose_changed?, heading_true?}], radio?: [observation]}` | `{estimate}` after the batch |
/// | `position.ble.beacons` / `position.ble.scan` | `[beacon]` / `{timestamp_ms, readings}` | `{beacons}` / `{estimate}` |
/// | `position.rtt.access_points` / `position.rtt.scan` | `[ap]` / `{timestamp_ms, ranges}` | `{access_points}` / `{estimate}` |
/// | `position.estimate` | — | `{estimate, stats}` |
/// | `position.reset` | — | `{}` |
pub(crate) fn call(engine: &mut PositionEngine, nav: &NavSession, mut guidance: Option<Guidance>, method: &str, payload: &[u8]) -> Result<Value, ApiError> {
    let mask = nav.mask();
    let prev_seq = engine.estimate().map(|e| e.seq);
    let out = match method {
        "position.pin" => {
            let call: PinCall = parse(payload)?;
            let node = call.at.node(nav.package())?;
            estimate_json(nav, &mut guidance, Some(engine.pin_node(mask, node, call.timestamp_ms)), prev_seq)
        }
        "position.quick_picks" => json!({ "picks": to_value(&engine.quick_picks()) }),
        "position.quick_pick" => {
            let call: QuickPickCall = parse(payload)?;
            estimate_json(nav, &mut guidance, Some(engine.quick_pick(mask, call.poi_id.as_deref(), call.node_id, call.timestamp_ms)?), prev_seq)
        }
        "position.anchors.set" => {
            let registry = AnchorRegistry::from_json(payload)?;
            let anchors = registry.len();
            engine.set_anchor_registry(registry);
            json!({ "anchors": anchors })
        }
        "position.scan_anchor" => {
            let call: ScanCall = parse(payload)?;
            let (anchor, estimate) = engine.scan_anchor(mask, &call.payload, call.timestamp_ms, call.pressure_hpa)?;
            let mut out = estimate_json(nav, &mut guidance, Some(estimate), prev_seq);
            out["anchor"] = to_value(&anchor);
            out
        }
        "position.set_floor" => {
            let call: SetFloorCall = parse(payload)?;
            let estimate = engine.set_floor(mask, &call.level_id, call.timestamp_ms, call.pressure_hpa)?;
            estimate_json(nav, &mut guidance, Some(estimate), prev_seq)
        }
        "position.scrub" => {
            let call: ScrubCall = parse(payload)?;
            let route = guidance.as_ref().map(|g| g.route).ok_or_else(|| ApiError::new("no_active_route", "there is no active guidance to scrub along"))?;
            let target = match (call.step_index, call.progress_m) {
                (Some(step), None) => ScrubTarget::Step(step),
                (None, Some(m)) => ScrubTarget::ProgressM(m),
                _ => return Err(ApiError::new("invalid_request", "give exactly one of step_index and progress_m")),
            };
            estimate_json(nav, &mut guidance, Some(engine.scrub_route(mask, route, target, call.timestamp_ms)?), prev_seq)
        }
        "position.sensors" => {
            let call: SensorsCall = parse(payload)?;
            enum Input<'a> {
                Baro(BaroSample),
                Step(PdrStep),
                Radio(&'a RadioObservation),
            }
            let mut inputs: Vec<(i64, Input)> = Vec::with_capacity(call.baro.len() + call.steps.len() + call.radio.len());
            inputs.extend(call.baro.iter().map(|&b| (b.timestamp_ms, Input::Baro(b))));
            inputs.extend(call.steps.iter().map(|&s| (s.timestamp_ms, Input::Step(s))));
            inputs.extend(call.radio.iter().map(|r| (r.timestamp_ms, Input::Radio(r))));
            inputs.sort_by_key(|&(t, _)| t);
            let mut last: Option<PositionEstimate> = None;
            let mut relocated = false;
            let mut seen_seq = prev_seq.unwrap_or(0);
            for (_, input) in inputs {
                let out = match input {
                    Input::Baro(b) => engine.on_barometer(mask, b),
                    Input::Step(s) => engine.on_step(mask, s),
                    Input::Radio(r) => engine.on_radio(mask, r),
                };
                if let Some(est) = out {
                    if est.seq > seen_seq {
                        relocated |= est.relocated;
                        seen_seq = est.seq;
                    }
                    last = Some(est);
                }
            }
            if let Some(est) = &mut last {
                if prev_seq.is_none_or(|prev| est.seq > prev) {
                    est.relocated |= relocated;
                } else {
                    est.relocated = false;
                }
            }
            match last {
                Some(estimate) => estimate_json(nav, &mut guidance, Some(estimate), prev_seq),
                // Nothing new to track: the latest estimate, as `position.estimate` reports it.
                None => json!({ "estimate": engine.estimate().map(to_value) }),
            }
        }
        "position.ble.beacons" => {
            let beacons: Vec<BeaconSpec> = parse(payload)?;
            json!({ "beacons": engine.set_ble_beacons(&beacons) })
        }
        "position.ble.scan" => estimate_json(nav, &mut guidance, engine.on_ble_scan(mask, &parse::<BleScan>(payload)?), prev_seq),
        "position.rtt.access_points" => {
            let aps: Vec<RttAccessPoint> = parse(payload)?;
            engine.set_rtt_access_points(&aps);
            json!({ "access_points": aps.len() })
        }
        "position.rtt.scan" => estimate_json(nav, &mut guidance, engine.on_rtt_scan(mask, &parse::<RttScan>(payload)?), prev_seq),
        "position.estimate" => json!({ "estimate": engine.estimate().map(to_value), "stats": to_value(&engine.stats()) }),
        "position.reset" => {
            engine.reset();
            json!({})
        }
        other => return Err(ApiError::new("unknown_method", format!("unknown method {other:?}"))),
    };
    Ok(out)
}

#[cfg(test)]
mod tests {
    use knz_core::package::Verify;
    use knz_core::testkit::{demo_station, DemoOptions};
    use serde_json::{json, Value};

    use crate::api::{Package, Session};

    fn call(session: &mut Session, method: &str, payload: Value) -> Value {
        serde_json::from_str(&session.call(method, payload.to_string().as_bytes()).unwrap_or_else(|e| panic!("{method}: {e}"))).unwrap()
    }

    #[test]
    fn position_methods_round_trip_through_the_json_bridge() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let graph = package.core().graph();
        let node_id = graph.node_id(0);
        let mut session = Session::new(&package);

        // Nothing until the traveller fixes a position.
        assert_eq!(call(&mut session, "position.estimate", json!({}))["estimate"], Value::Null);
        assert!(call(&mut session, "position.quick_picks", json!({}))["picks"].is_array());

        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": node_id }, "timestamp_ms": 1_000 }));
        let estimate = &pinned["estimate"];
        assert_eq!(estimate["tier"], "manual");
        assert_eq!(estimate["fence"]["package_generation"], json!(package.generation()));
        let seq = estimate["seq"].as_u64().unwrap();

        let sensors = json!({
            "baro": (0..20).map(|k| json!({ "timestamp_ms": 1_100 + k * 100, "pressure_hpa": 1_005.0 })).collect::<Vec<_>>(),
            "steps": [
                { "timestamp_ms": 2_000, "step_length_m": 0.7, "heading_deg": 90.0 },
                { "timestamp_ms": 2_500, "step_length_m": 0.7, "heading_deg": 90.0, "yaw_rel_deg": 12.5, "pose_changed": false, "heading_true": true },
            ],
        });
        let after = call(&mut session, "position.sensors", sensors);
        assert!(after["estimate"]["seq"].as_u64().unwrap() > seq);
        assert_eq!(after["estimate"]["baro"]["piston_spike_rejected"], false);

        let scanned =
            call(&mut session, "position.scan_anchor", json!({ "payload": format!("node:{node_id}"), "timestamp_ms": 4_000, "pressure_hpa": 1_004.0 }));
        assert_eq!(scanned["anchor"]["matched"], "node");
        assert_eq!(scanned["estimate"]["tier"], "anchor");
        assert_eq!(scanned["estimate"]["baro"]["filtered_hpa"], 1_004.0);

        let error = session.call("position.scan_anchor", json!({ "payload": "QR-nowhere", "timestamp_ms": 5_000 }).to_string().as_bytes()).unwrap_err();
        assert_eq!(error.code, "unknown_anchor");
        let error = session.call("position.scrub", json!({ "step_index": 0, "timestamp_ms": 5_000 }).to_string().as_bytes()).unwrap_err();
        assert_eq!(error.code, "no_active_route");

        // A blocked asset bumps the overlay revision the next estimate carries.
        let revision = call(&mut session, "session.fence", json!({}))["overlay_revision"].as_u64().unwrap();
        let asset = graph.assets().iter().find(|a| a.connector.is_some()).map(|a| a.key.to_string()).unwrap();
        call(&mut session, "asset.block", json!({ "asset_id": asset }));
        let after = call(&mut session, "position.sensors", json!({ "baro": [{ "timestamp_ms": 6_000, "pressure_hpa": 1_004.0 }] }));
        assert!(after["estimate"]["fence"]["overlay_revision"].as_u64().unwrap() > revision);

        assert_eq!(call(&mut session, "position.reset", json!({})), json!({}));
        assert_eq!(call(&mut session, "position.estimate", json!({}))["estimate"], Value::Null);
    }

    #[test]
    fn estimates_carry_route_progress_while_guidance_is_active() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);

        // No guidance, no progress.
        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));
        assert!(pinned.get("route_progress").is_none());

        let route = call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 201 }, "profile": "shortest", "now_unix_ms": 0 }));
        assert_eq!(route["outcome"], "route");

        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 2_000 }));
        let progress = &pinned["route_progress"];
        assert_eq!(progress["state"], "on_route");
        assert_eq!(progress["route_is_current"], true);
        let start_remaining = progress["remaining_m"].as_f64().unwrap();
        assert!(start_remaining > 0.0);

        let scanned = call(&mut session, "position.scan_anchor", json!({ "payload": "node:201", "timestamp_ms": 3_000 }));
        assert_eq!(scanned["anchor"]["matched"], "node");
        assert_eq!(scanned["route_progress"]["state"], "arrived");

        // Back to the start by a Tier 0 fix: the tracker restarts rather than refusing the jump.
        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 4_000 }));
        assert_eq!(pinned["route_progress"]["remaining_m"].as_f64().unwrap(), start_remaining);

        let sensors = call(&mut session, "position.sensors", json!({ "baro": [{ "timestamp_ms": 4_100, "pressure_hpa": 1_005.0 }] }));
        assert!(sensors["route_progress"]["progress_m"].is_number());
        // An empty batch has no fresh estimate to track.
        let idle = call(&mut session, "position.sensors", json!({}));
        assert!(idle["estimate"].is_object() && idle.get("route_progress").is_none());
    }

    #[test]
    fn a_dropped_input_never_rewinds_route_progress() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let route = call(&mut session, "route.plan", json!({ "from": { "node_id": 100 }, "to": { "node_id": 201 }, "profile": "shortest", "now_unix_ms": 0 }));
        let points = route["guidance"]["points"].as_array().unwrap();
        let mid = &points[points.len() / 2]["xyz"];

        let pinned = call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 10_000 }));
        let start = pinned["route_progress"]["progress_m"].as_f64().unwrap();
        let ahead = call(&mut session, "track.update", json!({ "x": mid[0], "y": mid[1] }));
        let progressed = ahead["progress_m"].as_f64().unwrap();
        assert!(progressed > start + 1.0, "{start} → {progressed}");

        // Each of these is dropped by the engine, which hands back the pin
        // it already reported: a Tier 0 estimate the tracker must not restart from.
        let dropped = [
            ("position.sensors", json!({ "baro": [{ "timestamp_ms": 1_000, "pressure_hpa": 1_005.0 }] })),
            ("position.sensors", json!({ "steps": [{ "timestamp_ms": 2_000, "step_length_m": 0.7, "heading_deg": 90.0 }] })),
            ("position.sensors", json!({ "baro": [{ "timestamp_ms": 20_000, "pressure_hpa": 0.0 }, { "timestamp_ms": 20_100, "pressure_hpa": -1.0 }] })),
            ("position.sensors", json!({ "steps": [{ "timestamp_ms": 20_200, "step_length_m": 0.0, "heading_deg": 90.0 }] })),
            ("position.sensors", json!({ "radio": [{ "timestamp_ms": 20_300, "lon": 10.0, "lat": 45.0, "accuracy_m": -1.0, "source": "wifi_rtt" }] })),
            ("position.ble.scan", json!({ "timestamp_ms": 500, "readings": [] })),
            ("position.rtt.scan", json!({ "timestamp_ms": 500, "ranges": [] })),
        ];
        for (method, payload) in dropped {
            let out = call(&mut session, method, payload.clone());
            assert!(out.get("route_progress").is_none(), "{method} {payload}: {out}");
            if out["estimate"].is_object() {
                assert_eq!(out["estimate"]["seq"], pinned["estimate"]["seq"], "{method} {payload}");
            }
        }
        let again = call(&mut session, "track.update", json!({ "x": mid[0], "y": mid[1] }));
        assert!(again["progress_m"].as_f64().unwrap() >= progressed, "{again}");
    }

    #[test]
    fn estimate_seq_keeps_rising_across_package_swaps() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let mut seq = 0;
        for swap in 0..3 {
            for (k, method) in ["position.pin", "position.sensors"].into_iter().enumerate() {
                let t = 1_000 * (swap * 10 + k as i64 + 1);
                let payload = match method {
                    "position.pin" => json!({ "at": { "node_id": 100 }, "timestamp_ms": t }),
                    _ => json!({ "baro": [{ "timestamp_ms": t, "pressure_hpa": 1_005.0 }] }),
                };
                let next = call(&mut session, method, payload)["estimate"]["seq"].as_u64().unwrap();
                assert!(next > seq, "swap {swap}, {method}: seq {next} after {seq}");
                seq = next;
            }
            let update = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
            assert!(session.stage_package(&update));
            assert!(session.commit_staged_package().is_some());
            assert_eq!(call(&mut session, "position.estimate", json!({}))["estimate"], Value::Null, "the old position went with the old package");
        }
    }

    #[test]
    fn faulty_pressures_still_return_a_finite_estimate() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        call(&mut session, "position.sensors", json!({ "baro": [{ "timestamp_ms": 900, "pressure_hpa": 1_005.0 }] }));
        call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));
        for (k, bad) in [0.0, -1.0, 1e9, 1e30].into_iter().enumerate() {
            let out = call(&mut session, "position.sensors", json!({ "baro": [{ "timestamp_ms": 1_100 + k as i64 * 100, "pressure_hpa": bad }] }));
            let estimate = &out["estimate"];
            assert!(estimate.is_object(), "{bad} hPa: {out}");
            assert!(estimate["accuracy_m"].as_f64().is_some_and(f64::is_finite), "{bad} hPa: {out}");
            assert!(estimate["baro"]["altitude_m"].is_number(), "{bad} hPa: {out}");
            assert!(estimate["hypotheses"].as_u64().unwrap() > 0);
        }

        // A fix with no barometer yet calibrates on the next sample: a faulty
        // one must not become the reference.
        for bad in [0.0, -1.0, 1e9] {
            let mut session = Session::new(&package);
            call(&mut session, "position.pin", json!({ "at": { "node_id": 100 }, "timestamp_ms": 1_000 }));
            let out = call(&mut session, "position.sensors", json!({ "baro": [{ "timestamp_ms": 1_100, "pressure_hpa": bad }] }));
            let estimate = &out["estimate"];
            assert!(estimate["accuracy_m"].as_f64().is_some_and(f64::is_finite), "{bad} hPa: {out}");
            assert!(estimate["hypotheses"].as_u64().unwrap() > 0, "{bad} hPa killed the beam: {out}");
            let out = call(&mut session, "position.sensors", json!({ "baro": [{ "timestamp_ms": 1_200, "pressure_hpa": 1_005.0 }] }));
            assert!(out["estimate"]["baro"]["altitude_m"].as_f64().is_some_and(f64::is_finite), "{bad} hPa: {out}");
        }
    }

    #[test]
    fn dropped_sensor_batch_never_re_emits_stale_relocated_flag() {
        let package = Package::from_vec(demo_station(&DemoOptions::v1_1()).build(), Verify::Full).unwrap();
        let mut session = Session::new(&package);
        let graph = package.core().graph();
        let start = graph.node_id(0);
        let far_node = (0..graph.node_count() as u32)
            .find(|&n| {
                let a = graph.node_xyz(0);
                let b = graph.node_xyz(n);
                graph.node_level(n) == graph.node_level(0) && (b[0] - a[0]).hypot(b[1] - a[1]) > 20.0
            })
            .expect("demo station has nodes > 20 m apart on start floor");
        let far_xyz = graph.node_xyz(far_node);
        let [lon, lat] = knz_position::radio::to_lon_lat(package.core(), far_xyz[0], far_xyz[1]);
        let level_id = package.core().levels().get(graph.node_level(far_node)).level_id.clone();

        call(&mut session, "position.pin", json!({ "at": { "node_id": start }, "timestamp_ms": 1_000 }));
        let mut reloc = Value::Null;
        for k in 0..4i64 {
            reloc = call(
                &mut session,
                "position.sensors",
                json!({
                    "radio": [{
                        "timestamp_ms": 2_000 + k * 1_000,
                        "lon": lon,
                        "lat": lat,
                        "level_id": level_id,
                        "accuracy_m": 1.5,
                        "source": "wifi_rtt"
                    }]
                }),
            );
        }
        assert_eq!(reloc["estimate"]["relocated"], true, "expected relocalization: {reloc}");
        let reloc_seq = reloc["estimate"]["seq"].as_u64().unwrap();

        // A subsequent batch containing only rejected inputs must not re-emit `relocated: true`.
        let dropped = call(
            &mut session,
            "position.sensors",
            json!({
                "baro": [{ "timestamp_ms": 100, "pressure_hpa": 1_005.0 }],
                "steps": [{ "timestamp_ms": 6_000, "step_length_m": 0.0, "heading_deg": 90.0 }],
                "radio": [{ "timestamp_ms": 6_100, "lon": lon, "lat": lat, "accuracy_m": -1.0, "source": "wifi_rtt" }]
            }),
        );
        assert_eq!(dropped["estimate"]["seq"].as_u64().unwrap(), reloc_seq);
        assert_eq!(dropped["estimate"]["relocated"], false, "stale relocated must not re-emit: {dropped}");
    }
}
