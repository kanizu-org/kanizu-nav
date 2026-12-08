//! Clean-room synthetic integration tests for `knz_trace_replay`.
//!
//! Includes `examples/knz_trace_replay.rs` directly via `#[path]` so zero replay code
//! enters `libknz-position` or mobile FFI binaries.

#[path = "../examples/knz_trace_replay.rs"]
#[allow(dead_code)]
mod replay;

use knz_core::routing::overlay::GraphOverlayMask;
use knz_position::sim;
use knz_position::{EngineConfig, PositionEngine};
use serde_json::json;

#[test]
fn parses_v1_and_v2_and_tolerates_truncated_tail() {
    let pkg = sim::load(&sim::synthetic_station());
    let start_node = pkg.graph().node_id(0);
    let start_xyz = pkg.graph().node_xyz(0);
    let start_level = pkg.levels().get(pkg.graph().node_level(0)).level_id.clone();

    let v1_trace = format!(
        "{}\n{}\n{}\n{}\n{{\"type\":\"raw_sensors\",\"elapsed_ms\":999",
        json!({
            "type": "header",
            "schema": "knz-field-trace-v1",
            "station_id": "synthetic-station",
            "platform": "ios",
            "package_generation": 1,
            "started_unix_ms": 1_700_000_000_000_i64,
            "started_monotonic_ms": 50_000_i64
        }),
        json!({
            "type": "engine_snapshot",
            "unix_ms": 1_700_000_000_100_i64,
            "monotonic_ms": 50_100_i64,
            "elapsed_ms": 100,
            "phase": "explore",
            "floor_id": start_level,
            "x_m": start_xyz[0],
            "y_m": start_xyz[1],
            "stale": false
        }),
        json!({
            "type": "raw_sensors",
            "unix_ms": 1_700_000_000_500_i64,
            "monotonic_ms": 50_500_i64,
            "elapsed_ms": 500,
            "baro_kpa": 101.325
        }),
        json!({
            "type": "mark",
            "unix_ms": 1_700_000_000_800_i64,
            "monotonic_ms": 50_800_i64,
            "elapsed_ms": 800,
            "seq": 1,
            "label": "cp1",
            "gt_node_id": start_node
        })
    );

    let report = replay::replay_trace(&pkg, &v1_trace, &[]);
    assert_eq!(report.metadata.schema, "knz-field-trace-v1");
    assert_eq!(report.metadata.malformed_lines, 1, "truncated trailing line must be ignored cleanly");
    assert!(report.metadata.seeded_from_initial_snapshot);
    assert_eq!(report.metadata.baro_replayed, 1);
    assert_eq!(report.metadata.gt_checkpoints, 1);
    assert_eq!(report.gate1_floor_accuracy.status, replay::GateStatus::Pass);
    assert_eq!(report.gate3_horizontal_error.status, replay::GateStatus::Pass);
    assert!(report.all_applicable_gates_passed);
}

#[test]
fn replays_v2_user_fix_sensors_and_scores_all_four_gates() {
    let pkg = sim::load(&sim::synthetic_station());
    let graph = pkg.graph();
    let levels = pkg.levels();

    // Find two distinct floors in the synthetic station.
    let node_a: u32 = 0;
    let level_a = graph.node_level(node_a);
    let group_a = levels.group_of(level_a).canonical_level;
    let node_a_id = graph.node_id(node_a);
    let xyz_a = graph.node_xyz(node_a);
    let level_a_id = levels.get(level_a).level_id.clone();

    let node_b = (0..graph.node_count() as u32)
        .find(|&n| levels.group_of(graph.node_level(n)).canonical_level != group_a)
        .expect("synthetic station must have multiple floors");
    let level_b = graph.node_level(node_b);
    let node_b_id = graph.node_id(node_b);
    let xyz_b = graph.node_xyz(node_b);
    let level_b_id = levels.get(level_b).level_id.clone();

    // Verify engine accepts the sequence and grab realistic live snapshot coordinates.
    let mask = GraphOverlayMask::new(graph);
    let mut reference_engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let base_unix: i64 = 1_700_000_000_000;
    let est0 = reference_engine.pin_node(&mask, node_a, base_unix + 100);
    let _ = reference_engine.on_barometer(&mask, knz_position::BaroSample { timestamp_ms: base_unix + 500, pressure_hpa: 1013.25 });
    let est_step = reference_engine
        .on_step(&mask, knz_position::PdrStep::simple(base_unix + 1_000, 0.7, 90.0, 15.0))
        .unwrap_or_else(|| est0.clone());

    let lines = vec![
        json!({
            "type": "header",
            "schema": "knz-field-trace-v2",
            "station_id": "synthetic-station",
            "platform": "android",
            "package_generation": 2,
            "started_unix_ms": base_unix,
            "started_monotonic_ms": 10_000_i64
        })
        .to_string(),
        json!({
            "type": "user_fix",
            "unix_ms": base_unix + 100,
            "monotonic_ms": 10_100,
            "elapsed_ms": 100,
            "kind": "pin",
            "payload": {
                "at": { "node_id": node_a_id },
                "timestamp_ms": base_unix + 100
            }
        })
        .to_string(),
        json!({
            "type": "engine_snapshot",
            "unix_ms": base_unix + 150,
            "monotonic_ms": 10_150,
            "elapsed_ms": 150,
            "phase": "explore",
            "floor_id": est0.level_id,
            "x_m": est0.xyz[0],
            "y_m": est0.xyz[1],
            "tier": "manual",
            "floor_locked": true
        })
        .to_string(),
        json!({
            "type": "mark",
            "unix_ms": base_unix + 200,
            "monotonic_ms": 10_200,
            "elapsed_ms": 200,
            "seq": 1,
            "label": "start_cp",
            "floor_id": level_a_id,
            "x_m": xyz_a[0],
            "y_m": xyz_a[1],
            "est_floor_id": level_a_id,
            "est_x_m": xyz_a[0],
            "est_y_m": xyz_a[1],
            "gt_label": "start_gt",
            "gt_floor_id": level_a_id,
            "gt_x_m": xyz_a[0],
            "gt_y_m": xyz_a[1]
        })
        .to_string(),
        json!({
            "type": "raw_sensors",
            "unix_ms": base_unix + 1_100,
            "monotonic_ms": 11_100,
            "elapsed_ms": 1_100,
            "yaw_rel_deg": 90.0,
            "gravity_g": [0.0, 0.0, 1.0],
            "baro_batch": [
                { "timestamp_ms": base_unix + 500, "pressure_hpa": 1013.25 },
                { "timestamp_ms": base_unix + 900, "pressure_hpa": 1013.24 }
            ],
            "steps_batch": [
                {
                    "timestamp_ms": base_unix + 1_000,
                    "step_length_m": 0.7,
                    "heading_deg": 90.0,
                    "heading_accuracy_deg": 15.0,
                    "yaw_rel_deg": 90.0,
                    "pose_changed": false
                }
            ],
            "imu_chunks": [
                [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0],
                [20.0, 0.01, -0.01, 1.02, 0.0, 0.0, 0.01, 0.02]
            ]
        })
        .to_string(),
        json!({
            "type": "mark",
            "unix_ms": base_unix + 1_200,
            "monotonic_ms": 11_200,
            "elapsed_ms": 1_200,
            "seq": 2,
            "label": "same_floor_cp",
            "gt_floor_id": level_a_id,
            "gt_x_m": est_step.xyz[0],
            "gt_y_m": est_step.xyz[1]
        })
        .to_string(),
        // Transition to floor B via Tier-0 confirm_floor / pin, verified by mark #3 via --gt-csv!
        json!({
            "type": "mark",
            "unix_ms": base_unix + 3_000,
            "monotonic_ms": 13_000,
            "elapsed_ms": 3_000,
            "seq": 3,
            "label": "arrived_floor_b"
        })
        .to_string(),
        json!({
            "type": "user_fix",
            "unix_ms": base_unix + 3_800,
            "monotonic_ms": 13_800,
            "elapsed_ms": 3_800,
            "kind": "pin",
            "payload": {
                "at": { "node_id": node_b_id },
                "timestamp_ms": base_unix + 3_800
            }
        })
        .to_string(),
        json!({
            "type": "mark",
            "unix_ms": base_unix + 4_000,
            "monotonic_ms": 14_000,
            "elapsed_ms": 4_000,
            "seq": 4,
            "label": "settled_floor_b",
            "gt_node_id": node_b_id
        })
        .to_string(),
    ];
    let trace_jsonl = lines.join("\n");

    let gt_csv = format!("mark_seq,floor_id,x_m,y_m,label\n3,{level_b_id},{:.3},{:.3},csv_arrival\n", xyz_b[0], xyz_b[1]);
    let parsed_csv = replay::parse_gt_csv(&gt_csv).expect("gt-csv should parse cleanly");
    assert_eq!(parsed_csv.len(), 1);
    assert_eq!(parsed_csv[0].mark_seq, Some(3));

    let report = replay::replay_trace(&pkg, &trace_jsonl, &parsed_csv);
    assert_eq!(report.metadata.schema, "knz-field-trace-v2");
    assert_eq!(report.metadata.user_fix_events, 2);
    assert_eq!(report.metadata.steps_replayed, 1);
    assert_eq!(report.metadata.baro_replayed, 2);
    assert_eq!(report.metadata.imu_chunks_seen, 2);
    assert_eq!(report.metadata.gt_checkpoints, 4);
    assert!(!report.metadata.seeded_from_initial_snapshot);

    // Gate 2: intervals 1 -> 2 (floor A) and 3 -> 4 (floor B) had 0 false flips.
    assert_eq!(report.gate2_false_flips.same_floor_intervals, 2);
    assert_eq!(report.gate2_false_flips.false_floor_flips, 0);
    assert_eq!(report.gate2_false_flips.status, replay::GateStatus::Pass);

    // Gate 4: transition from mark #2 (floor A) -> mark #3 (floor B at 3000 ms) locked at 3800 ms -> 0.8 s <= 3.0 s!
    assert_eq!(report.gate4_transition_latency.transitions_total, 1);
    assert_eq!(report.gate4_transition_latency.missed_transitions, 0);
    let max_s = report.gate4_transition_latency.max_s.expect("transition latency should exist");
    assert!((max_s - 0.8).abs() < 1e-6, "expected 0.8s latency, got {max_s}");
    assert_eq!(report.gate4_transition_latency.status, replay::GateStatus::Pass);

    // JSON serialization and human table formatting must succeed without panicking.
    let json_str = serde_json::to_string(&report).expect("report must serialize to JSON");
    assert!(json_str.contains("\"gate1_floor_accuracy\""));
    assert!(json_str.contains("\"gate4_transition_latency\""));
    let human = replay::format_human_report(&report);
    assert!(human.contains("Gate 1"));
    assert!(human.contains("Gate 4"));
}

#[test]
fn detects_false_floor_flip_and_high_horizontal_error() {
    let pkg = sim::load(&sim::synthetic_station());
    let graph = pkg.graph();
    let levels = pkg.levels();

    let node_a: u32 = 0;
    let level_a = graph.node_level(node_a);
    let group_a = levels.group_of(level_a).canonical_level;
    let node_a_id = graph.node_id(node_a);
    let xyz_a = graph.node_xyz(node_a);
    let level_a_id = levels.get(level_a).level_id.clone();

    let node_b = (0..graph.node_count() as u32)
        .find(|&n| levels.group_of(graph.node_level(n)).canonical_level != group_a)
        .expect("synthetic station must have multiple floors");
    let node_b_id = graph.node_id(node_b);

    let base_unix: i64 = 1_700_000_000_000;
    let trace = [
        json!({ "type": "header", "schema": "knz-field-trace-v2", "station_id": "synthetic-station", "platform": "ios" }),
        json!({ "type": "user_fix", "elapsed_ms": 100, "unix_ms": base_unix + 100, "kind": "pin", "payload": { "at": { "node_id": node_a_id }, "timestamp_ms": base_unix + 100 } }),
        // Brief false flip onto floor B in between two same-floor GT checkpoints on floor A.
        json!({ "type": "user_fix", "elapsed_ms": 500, "unix_ms": base_unix + 500, "kind": "pin", "payload": { "at": { "node_id": node_b_id }, "timestamp_ms": base_unix + 500 } }),
        json!({ "type": "user_fix", "elapsed_ms": 900, "unix_ms": base_unix + 900, "kind": "pin", "payload": { "at": { "node_id": node_a_id }, "timestamp_ms": base_unix + 900 } }),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");

    let csv = format!(
        "elapsed_ms,floor_id,x_m,y_m,label\n150,{level_a_id},{:.2},{:.2},cp1\n950,{level_a_id},{:.2},{:.2},cp2\n",
        xyz_a[0] + 5.0,
        xyz_a[1],
        xyz_a[0] + 6.0,
        xyz_a[1]
    );
    let gt = replay::parse_gt_csv(&csv).unwrap();
    let report = replay::replay_trace(&pkg, &trace, &gt);

    assert_eq!(report.gate1_floor_accuracy.status, replay::GateStatus::Pass);
    assert_eq!(report.gate2_false_flips.false_floor_flips, 1);
    assert_eq!(report.gate2_false_flips.status, replay::GateStatus::Fail);
    assert_eq!(report.gate3_horizontal_error.status, replay::GateStatus::Fail);
    assert!(!report.all_applicable_gates_passed);
}

#[test]
fn seeds_v2_trace_from_initial_snapshot_when_recording_starts_after_pin() {
    let pkg = sim::load(&sim::synthetic_station());
    let graph = pkg.graph();
    let levels = pkg.levels();

    let node_a: u32 = 0;
    let level_a = graph.node_level(node_a);
    let node_a_id = graph.node_id(node_a);
    let xyz_a = graph.node_xyz(node_a);
    let level_a_id = levels.get(level_a).level_id.clone();

    let base_unix: i64 = 1_700_000_000_000;
    // Reference engine pinned at node_a, then fed baro + step to get expected end coordinates.
    let mask = GraphOverlayMask::new(graph);
    let mut ref_engine = PositionEngine::new(pkg.clone(), EngineConfig::default());
    let _ = ref_engine.pin_node(&mask, node_a, base_unix + 50);
    let _ = ref_engine.on_barometer(&mask, knz_position::BaroSample { timestamp_ms: base_unix + 500, pressure_hpa: 1013.25 });
    let est_after = ref_engine
        .on_step(&mask, knz_position::PdrStep::simple(base_unix + 500, 0.7, 90.0, 15.0))
        .expect("step after seed must produce estimate");

    // v2 trace with ZERO `user_fix` events: opens with forced `engine_snapshot` carrying `node_id`,
    // followed by an equal-timestamp baro+step flush and two GT marks.
    let trace = [
        json!({
            "type": "header",
            "schema": "knz-field-trace-v2",
            "station_id": "synthetic-station",
            "platform": "ios",
            "imu_accel_convention": "coremotion_neg_proper",
            "imu_lin_az_sign": "up_positive",
            "started_unix_ms": base_unix,
            "started_monotonic_ms": 1_000_i64
        }),
        json!({
            "type": "engine_snapshot",
            "unix_ms": base_unix + 50,
            "monotonic_ms": 1_050_i64,
            "elapsed_ms": 50,
            "phase": "explore",
            "floor_id": level_a_id,
            "node_id": node_a_id,
            "x_m": xyz_a[0],
            "y_m": xyz_a[1],
            "tier": "manual",
            "floor_locked": true
        }),
        json!({
            "type": "mark",
            "unix_ms": base_unix + 100,
            "monotonic_ms": 1_100_i64,
            "elapsed_ms": 100,
            "seq": 1,
            "label": "start_cp",
            "gt_node_id": node_a_id
        }),
        json!({
            "type": "raw_sensors",
            "unix_ms": base_unix + 600,
            "monotonic_ms": 1_600_i64,
            "elapsed_ms": 600,
            "baro_batch": [
                { "timestamp_ms": base_unix + 500, "pressure_hpa": 1013.25 }
            ],
            "steps_batch": [
                {
                    "timestamp_ms": base_unix + 500,
                    "step_length_m": 0.7,
                    "heading_deg": 90.0,
                    "heading_accuracy_deg": 15.0
                }
            ]
        }),
        json!({
            "type": "mark",
            "unix_ms": base_unix + 700,
            "monotonic_ms": 1_700_i64,
            "elapsed_ms": 700,
            "seq": 2,
            "label": "after_step_cp",
            "gt_floor_id": level_a_id,
            "gt_x_m": est_after.xyz[0],
            "gt_y_m": est_after.xyz[1]
        }),
    ]
    .iter()
    .map(ToString::to_string)
    .collect::<Vec<_>>()
    .join("\n");

    let report = replay::replay_trace(&pkg, &trace, &[]);
    assert_eq!(report.metadata.schema, "knz-field-trace-v2");
    assert_eq!(report.metadata.user_fix_events, 0);
    assert!(report.metadata.seeded_from_initial_snapshot, "v2 trace without user_fix must seed from initial engine_snapshot");
    assert_eq!(report.metadata.baro_replayed, 1);
    assert_eq!(report.metadata.steps_replayed, 1);
    assert!(report.metadata.replayed_estimates >= 3);
    assert_eq!(report.gate1_floor_accuracy.status, replay::GateStatus::Pass);
    assert_eq!(report.gate2_false_flips.status, replay::GateStatus::Pass);
    assert_eq!(report.gate3_horizontal_error.status, replay::GateStatus::Pass);
    assert!(report.all_applicable_gates_passed);
}
