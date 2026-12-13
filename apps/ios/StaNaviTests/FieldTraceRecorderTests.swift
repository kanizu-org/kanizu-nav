import Foundation
import XCTest
@testable import StaNavi

final class FieldTraceRecorderTests: XCTestCase {
    private var tempDir: URL!

    override func setUpWithError() throws {
        try super.setUpWithError()
        tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("knz-field-trace-tests-\(UUID().uuidString)", isDirectory: true)
        try FileManager.default.createDirectory(at: tempDir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        if let tempDir {
            try? FileManager.default.removeItem(at: tempDir)
        }
        try super.tearDownWithError()
    }

    func testRecordsValidJsonlWithSchemaMonotonicElapsedAndMarks() throws {
        var wallMs: Int64 = 1_700_000_000_000
        var monoMs: Int64 = 50_000
        let recorder = FieldTraceRecorder(
            tracesDir: tempDir,
            unixMs: { wallMs },
            monotonicMs: { monoMs },
            appVersion: "0.1.0 (1)",
            osVersion: "iOS 17.0",
            deviceModel: "SyntheticPhone"
        )

        // Writes while inactive are ignored and create no files.
        recorder.recordLocation(RawLocationSample(lat: 35.0, lon: 139.0, horizontalAccuracyM: 5.0))
        recorder.recordSensors(RawSensorsSample(headingDeg: 90.0))
        recorder.recordEngineSnapshot(EngineSnapshotSample(phase: "explore"), force: true)
        XCTAssertNil(recorder.recordMark(label: nil, floorId: nil, xM: nil, yM: nil))
        let filesBefore = (try? FileManager.default.contentsOfDirectory(atPath: tempDir.path)) ?? []
        XCTAssertEqual(filesBefore.count, 0)

        let startedMono = recorder.start(
            stationId: "synthetic-station",
            packageGeneration: 7,
            liveSensorsActive: true
        )
        XCTAssertEqual(startedMono, 50_000)
        XCTAssertTrue(recorder.isRecording)

        monoMs += 120
        wallMs += 120
        recorder.recordLocation(
            RawLocationSample(
                lat: 35.6812,
                lon: 139.7671,
                horizontalAccuracyM: 6.5,
                altitudeM: 12.3,
                verticalAccuracyM: 4.0,
                speedMps: 1.2,
                courseDeg: 180.0,
                floorLevel: 1,
                accuracyAuthorization: "full"
            )
        )

        monoMs += 250
        wallMs += 250
        recorder.recordSensors(
            RawSensorsSample(
                headingDeg: 142.5,
                headingAccuracyDeg: 10.0,
                magFieldUt: 47.2,
                magAccuracy: 2,
                baroKpa: 101.25,
                relAltitudeM: -2.4,
                accelG: [0.01, -0.02, -1.0],
                gyroRadS: [0.0, 0.05, -0.01],
                stepsBatch: [
                    [
                        "timestamp_ms": wallMs,
                        "step_length_m": 0.7,
                        "heading_deg": 142.5,
                    ]
                ]
            )
        )

        monoMs += 100
        wallMs += 100
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase: "navigating",
                floorId: "level-1f",
                xM: 12.4,
                yM: -8.2,
                headingDeg: 140.0,
                confidence: 0.92,
                uncertaintyM: 2.4,
                stale: false,
                activeStepIdx: 2,
                remainingM: 48.5,
                routeProfile: "fastest"
            ),
            force: false
        )
        // Within 250 ms throttle window: non-forced snapshot is skipped.
        monoMs += 100
        wallMs += 100
        recorder.recordEngineSnapshot(EngineSnapshotSample(phase: "navigating"), force: false)

        // Two manual checkpoints.
        monoMs += 300
        wallMs += 300
        XCTAssertEqual(recorder.recordMark(label: nil, floorId: "level-1f", xM: 13.0, yM: -7.5), 1)
        monoMs += 400
        wallMs += 400
        XCTAssertEqual(recorder.recordMark(label: "escalator_top", floorId: "level-2f", xM: 20.0, yM: 1.0), 2)
        XCTAssertEqual(recorder.markCount, 2)

        monoMs += 200
        wallMs += 200
        let url = recorder.stop()
        XCTAssertNotNil(url)
        XCTAssertFalse(recorder.isRecording)
        guard let url else { return }
        XCTAssertTrue(url.lastPathComponent.hasPrefix("trace-synthetic-station-"))
        XCTAssertTrue(url.lastPathComponent.hasSuffix(".jsonl"))

        // Idempotent double-stop returns nil and writes nothing further.
        XCTAssertNil(recorder.stop())
        XCTAssertNil(recorder.recordMark(label: nil, floorId: nil, xM: nil, yM: nil))

        let content = try String(contentsOf: url, encoding: .utf8)
        let lines = content.split(separator: "\n", omittingEmptySubsequences: true)
        XCTAssertEqual(lines.count, 7)

        let parsed: [[String: Any]] = try lines.map { line in
            let obj = try JSONSerialization.jsonObject(with: Data(line.utf8))
            guard let dict = obj as? [String: Any] else {
                XCTFail("Expected JSON object line")
                return [:]
            }
            return dict
        }

        let header = parsed[0]
        XCTAssertEqual(header["type"] as? String, "header")
        XCTAssertEqual(header["schema"] as? String, FieldTraceRecorder.schema)
        XCTAssertEqual(header["station_id"] as? String, "synthetic-station")
        XCTAssertEqual(header["package_generation"] as? Int, 7)
        XCTAssertEqual(header["platform"] as? String, "ios")
        XCTAssertEqual(header["live_sensors_active"] as? Bool, true)
        XCTAssertEqual((header["started_monotonic_ms"] as? NSNumber)?.int64Value, 50_000)

        var prevElapsed: Int64 = -1
        for idx in 1..<parsed.count {
            let elapsed = (parsed[idx]["elapsed_ms"] as? NSNumber)?.int64Value ?? -1
            XCTAssertGreaterThanOrEqual(elapsed, 0, "elapsed_ms must be >= 0 at line \(idx)")
            XCTAssertGreaterThanOrEqual(elapsed, prevElapsed, "elapsed_ms must be monotonic at line \(idx)")
            prevElapsed = elapsed
        }

        let loc = parsed[1]
        XCTAssertEqual(loc["type"] as? String, "raw_location")
        XCTAssertEqual(loc["floor_level"] as? Int, 1)
        XCTAssertEqual(loc["accuracy_authorization"] as? String, "full")

        let sensors = parsed[2]
        XCTAssertEqual(sensors["type"] as? String, "raw_sensors")
        XCTAssertEqual(sensors["baro_kpa"] as? Double ?? 0, 101.25, accuracy: 1e-4)
        XCTAssertEqual(sensors["rel_altitude_m"] as? Double ?? 0, -2.4, accuracy: 1e-4)
        XCTAssertEqual((sensors["accel_g"] as? [Double])?.count, 3)
        XCTAssertEqual((sensors["steps_batch"] as? [[String: Any]])?.count, 1)

        let snap = parsed[3]
        XCTAssertEqual(snap["type"] as? String, "engine_snapshot")
        XCTAssertEqual(snap["phase"] as? String, "navigating")
        XCTAssertEqual(snap["active_step_idx"] as? Int, 2)
        XCTAssertEqual(snap["route_profile"] as? String, "fastest")

        let mark1 = parsed[4]
        XCTAssertEqual(mark1["type"] as? String, "mark")
        XCTAssertEqual(mark1["seq"] as? Int, 1)
        XCTAssertEqual(mark1["label"] as? String, "mark_1")

        let mark2 = parsed[5]
        XCTAssertEqual(mark2["type"] as? String, "mark")
        XCTAssertEqual(mark2["seq"] as? Int, 2)
        XCTAssertEqual(mark2["label"] as? String, "escalator_top")

        let footer = parsed[6]
        XCTAssertEqual(footer["type"] as? String, "footer")
        XCTAssertEqual(footer["event_count"] as? Int, 5)
        XCTAssertEqual(footer["mark_count"] as? Int, 2)
    }

    func testSanitizesStationIdAndFormatsRecClock() {
        XCTAssertEqual(FieldTraceRecorder.sanitizeStationId("synthetic-station_1.0"), "synthetic-station_1.0")
        XCTAssertEqual(FieldTraceRecorder.sanitizeStationId("../bad/path:id!"), "bad_path_id")
        XCTAssertEqual(FieldTraceRecorder.sanitizeStationId("...///   "), "station")

        XCTAssertEqual(FieldTraceRecorder.formatRecClock(0), "REC 00:00.0")
        XCTAssertEqual(FieldTraceRecorder.formatRecClock(-500), "REC 00:00.0")
        XCTAssertEqual(FieldTraceRecorder.formatRecClock(65_740), "REC 01:05.7")
        XCTAssertEqual(FieldTraceRecorder.formatRecClock(754_999), "REC 12:34.9")
    }

    func testVersionTapUnlockerRequiresFiveTapsWithinThreeSeconds() {
        let unlocker = VersionTapUnlocker()
        XCTAssertFalse(unlocker.registerTap(nowMs: 1_000))
        XCTAssertFalse(unlocker.registerTap(nowMs: 1_500))
        XCTAssertFalse(unlocker.registerTap(nowMs: 2_000))
        XCTAssertFalse(unlocker.registerTap(nowMs: 2_500))
        XCTAssertTrue(unlocker.registerTap(nowMs: 3_000))

        // Spread over > 3 seconds must not unlock.
        XCTAssertFalse(unlocker.registerTap(nowMs: 10_000))
        XCTAssertFalse(unlocker.registerTap(nowMs: 11_000))
        XCTAssertFalse(unlocker.registerTap(nowMs: 12_000))
        XCTAssertFalse(unlocker.registerTap(nowMs: 13_500))
        XCTAssertFalse(unlocker.registerTap(nowMs: 15_000))
    }

    func testControllerFiveTapUnlockAndStationSwitchFlushesTrace() throws {
        let suiteName = "dev.kanizu.nav.tests.fieldtrace.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            XCTFail("Failed to create isolated UserDefaults")
            return
        }
        defer { defaults.removePersistentDomain(forName: suiteName) }

        var monoMs: Int64 = 1_000
        let recorder = FieldTraceRecorder(
            tracesDir: tempDir,
            unixMs: { 1_700_000_000_000 + monoMs },
            monotonicMs: { monoMs }
        )
        let sensors = TrackingSensorCollector()
        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        let controller = StationController(
            session: FakeSession(),
            defaults: defaults,
            sensorCollector: sensors,
            fieldTraceRecorder: recorder
        )
        controller.map = FakeMap()
        controller.load(info: info, pois: pois, lang: .en)

        XCTAssertFalse(controller.state.fieldToolsUnlocked)
        XCTAssertFalse(controller.state.fieldTraceRecording)

        for i in 0..<4 {
            XCTAssertFalse(controller.onAppVersionTap(nowMs: Int64(10_000 + i * 200)))
        }
        XCTAssertTrue(controller.onAppVersionTap(nowMs: 10_800))
        XCTAssertTrue(controller.state.fieldToolsUnlocked)

        controller.setFieldTraceRecording(true)
        XCTAssertTrue(controller.state.fieldTraceRecording)
        XCTAssertFalse(sensors.isActive)
        XCTAssertNotNil(sensors.attachedSink)

        monoMs += 500
        XCTAssertEqual(controller.recordFieldTraceMark(), 1)
        XCTAssertEqual(controller.state.fieldTraceMarkCount, 1)

        // Switching station stops & flushes trace cleanly.
        monoMs += 200
        controller.load(info: info, pois: pois, lang: .en)
        XCTAssertFalse(controller.state.fieldTraceRecording)
        XCTAssertNil(sensors.attachedSink)
        XCTAssertTrue(controller.state.fieldToolsUnlocked)
        let savedPath = controller.state.lastFieldTracePath
        XCTAssertNotNil(savedPath)
        if let savedPath {
            let content = try String(contentsOfFile: savedPath, encoding: .utf8)
            let lines = content.split(separator: "\n", omittingEmptySubsequences: true)
            XCTAssertGreaterThanOrEqual(lines.count, 4)
            let header = try JSONSerialization.jsonObject(with: Data(lines.first!.utf8)) as? [String: Any]
            XCTAssertEqual(header?["live_sensors_active"] as? Bool, false)
            let footer = try JSONSerialization.jsonObject(with: Data(lines.last!.utf8)) as? [String: Any]
            XCTAssertEqual(footer?["mark_count"] as? Int, 1)
        }

        // Stopping manually triggers one-shot pendingFieldTraceSharePath.
        monoMs += 1_000
        controller.setFieldTraceRecording(true)
        monoMs += 300
        let finished = controller.setFieldTraceRecording(false)
        XCTAssertNotNil(finished)
        XCTAssertEqual(controller.state.pendingFieldTraceSharePath, finished?.path)
        controller.consumeFieldTraceShare()
        XCTAssertNil(controller.state.pendingFieldTraceSharePath)
    }

    func testRecordsV2FieldsUserFixGtMarksAndExpandedSnapshot() throws {
        var wallMs: Int64 = 1_700_000_000_000
        var monoMs: Int64 = 5_000
        let recorder = FieldTraceRecorder(
            tracesDir: tempDir,
            unixMs: { wallMs },
            monotonicMs: { monoMs }
        )
        XCTAssertEqual(FieldTraceRecorder.schema, "knz-field-trace-v2")
        XCTAssertNotNil(recorder.start(stationId: "synthetic-station", packageGeneration: 3, liveSensorsActive: true))

        monoMs += 100
        wallMs += 100
        recorder.recordUserFix(kind: "pin", payload: ["at": ["poi_id": "poi-gate"], "timestamp_ms": wallMs])

        monoMs += 250
        wallMs += 250
        recorder.recordSensors(
            RawSensorsSample(
                yawRelDeg: 135.5,
                gravityG: [0.0, 0.0, -1.0],
                baroBatch: [["timestamp_ms": wallMs - 50, "pressure_hpa": 1012.4] as [String: Any]],
                radioBatch: [["timestamp_ms": wallMs - 20, "lon": 139.7, "lat": 35.6, "accuracy_m": 8.0, "source": "gnss_outdoor"] as [String: Any]],
                imuChunks: [
                    [0.0, 0.01, -0.01, -1.0, 0.0, 0.0, 0.02, 0.01],
                    [20.0, 0.02, 0.0, -1.05, 0.0, 0.0, 0.03, 0.05],
                    [20.0, Double.nan, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0],
                ]
            )
        )

        monoMs += 100
        wallMs += 100
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase: "explore",
                floorId: "level-1f",
                xM: 10.0,
                yM: 5.0,
                tier: "sensor",
                nodeId: 42,
                edgeId: 9,
                floorLocked: true,
                zoneAmbiguous: false,
                hypotheses: 16,
                verticalMode: "elevator",
                baroQuarantined: true,
                pistonSpikeRejected: true,
                spikesRejectedTotal: 3,
                baroAltitudeM: 4.2,
                baroFilteredHpa: 1012.35,
                radioVerdict: "accepted"
            ),
            force: true
        )

        monoMs += 200
        wallMs += 200
        let seq = recorder.recordMark(
            label: "cp_1",
            floorId: "level-1f",
            xM: 10.2,
            yM: 5.1,
            gtLabel: "Gate North",
            gtNodeId: 42,
            gtFloorId: "level-1f",
            gtXM: 10.0,
            gtYM: 5.0
        )
        XCTAssertEqual(seq, 1)

        guard let url = recorder.stop() else {
            XCTFail("Expected trace file URL")
            return
        }
        let content = try String(contentsOf: url, encoding: .utf8)
        let lines = content.split(separator: "\n", omittingEmptySubsequences: true)
        XCTAssertEqual(lines.count, 6)
        let parsed: [[String: Any]] = try lines.map { line in
            (try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any]) ?? [:]
        }

        XCTAssertEqual(parsed[0]["schema"] as? String, "knz-field-trace-v2")
        XCTAssertEqual(parsed[0]["imu_accel_convention"] as? String, "coremotion_neg_proper")
        XCTAssertEqual(parsed[0]["imu_lin_az_sign"] as? String, "up_positive")
        XCTAssertEqual(parsed[1]["type"] as? String, "user_fix")
        XCTAssertEqual(parsed[1]["kind"] as? String, "pin")

        let sensors = parsed[2]
        XCTAssertEqual(sensors["yaw_rel_deg"] as? Double ?? 0, 135.5, accuracy: 1e-4)
        XCTAssertEqual((sensors["gravity_g"] as? [Double])?.count, 3)
        XCTAssertNil(sensors["baro_kpa"])
        XCTAssertEqual((sensors["baro_batch"] as? [[String: Any]])?.count, 1)
        XCTAssertEqual((sensors["radio_batch"] as? [[String: Any]])?.count, 1)
        XCTAssertEqual((sensors["imu_chunks"] as? [[Double]])?.count, 2)

        let snap = parsed[3]
        XCTAssertEqual(snap["tier"] as? String, "sensor")
        XCTAssertEqual(snap["node_id"] as? Int, 42)
        XCTAssertEqual(snap["edge_id"] as? Int, 9)
        XCTAssertEqual(snap["floor_locked"] as? Bool, true)
        XCTAssertEqual(snap["zone_ambiguous"] as? Bool, false)
        XCTAssertEqual(snap["hypotheses"] as? Int, 16)
        XCTAssertEqual(snap["vertical_mode"] as? String, "elevator")
        XCTAssertEqual(snap["baro_quarantined"] as? Bool, true)
        XCTAssertEqual(snap["piston_spike_rejected"] as? Bool, true)
        XCTAssertEqual(snap["spikes_rejected_total"] as? Int, 3)
        XCTAssertEqual(snap["baro_altitude_m"] as? Double ?? 0, 4.2, accuracy: 1e-4)
        XCTAssertEqual(snap["baro_filtered_hpa"] as? Double ?? 0, 1012.35, accuracy: 1e-4)
        XCTAssertEqual(snap["radio_verdict"] as? String, "accepted")

        let mark = parsed[4]
        XCTAssertEqual(mark["floor_id"] as? String, "level-1f")
        XCTAssertEqual(mark["est_floor_id"] as? String, "level-1f")
        XCTAssertEqual(mark["est_x_m"] as? Double ?? 0, 10.2, accuracy: 1e-4)
        XCTAssertEqual(mark["gt_label"] as? String, "Gate North")
        XCTAssertEqual(mark["gt_node_id"] as? Int, 42)
        XCTAssertEqual(mark["gt_floor_id"] as? String, "level-1f")
        XCTAssertEqual(mark["gt_x_m"] as? Double ?? 0, 10.0, accuracy: 1e-4)
        XCTAssertEqual(mark["gt_y_m"] as? Double ?? 0, 5.0, accuracy: 1e-4)
    }

    func testExploreModeAcceptsLiveSensorsWhileRecordingAndEmitsUserFixEvents() throws {
        let suiteName = "dev.kanizu.nav.tests.fieldtrace.explore.\(UUID().uuidString)"
        guard let defaults = UserDefaults(suiteName: suiteName) else {
            XCTFail("Failed to create isolated UserDefaults")
            return
        }
        defer { defaults.removePersistentDomain(forName: suiteName) }

        var monoMs: Int64 = 1_000
        let recorder = FieldTraceRecorder(
            tracesDir: tempDir,
            unixMs: { 1_700_000_000_000 + monoMs },
            monotonicMs: { monoMs }
        )
        let sensors = TrackingSensorCollector()
        let session = FakeSession()
        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        let controller = StationController(
            session: session,
            defaults: defaults,
            sensorCollector: sensors,
            fieldTraceRecorder: recorder
        )
        let map = FakeMap()
        controller.map = map
        controller.load(info: info, pois: pois, lang: .en)

        controller.setLiveSensorsEnabled(true)
        controller.setFieldTraceRecording(true)
        XCTAssertTrue(sensors.isActive)

        monoMs += 300
        controller.onLiveSensorBatch([
            "baro": [["timestamp_ms": Int64(1_700_000_001_300), "pressure_hpa": 1012.5] as [String: Any]]
        ])
        XCTAssertEqual(session.count("position.sensors"), 1)

        monoMs += 300
        // A pin the traveller drops by hand (Reset start point is a demo control, off in live mode).
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"#
        controller.armTeleport()
        controller.onMapTap(x: 10, y: 20)
        monoMs += 300
        controller.confirmArrivedFloor("level-1f")
        monoMs += 300
        controller.confirmZone(paid: true)
        monoMs += 300
        controller.clearPosition()

        guard let url = controller.setFieldTraceRecording(false, triggerShareOnStop: false) else {
            XCTFail("Expected trace URL")
            return
        }
        let content = try String(contentsOf: url, encoding: .utf8)
        let lines = content.split(separator: "\n", omittingEmptySubsequences: true)
        let parsed: [[String: Any]] = try lines.map { line in
            (try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any]) ?? [:]
        }
        let fixKinds = parsed
            .filter { ($0["type"] as? String) == "user_fix" }
            .compactMap { $0["kind"] as? String }
        XCTAssertTrue(fixKinds.contains("pin"))
        XCTAssertTrue(fixKinds.contains("confirm_floor"))
        XCTAssertTrue(fixKinds.contains("confirm_zone"))
        XCTAssertTrue(fixKinds.contains("clear"))
    }

    func testEstimateDecodesTelemetryFieldsWithSafeDefaults() throws {
        let richJson = """
        {
            "xyz": [1.0, 2.0, 0.0],
            "level_id": "level-1f",
            "seq": 7,
            "accuracy_m": 1.8,
            "tier": "sensor",
            "node_id": 101,
            "edge_id": 22,
            "hypotheses": 14,
            "floor_locked": true,
            "floor_confidence": 0.96,
            "zone_ambiguous": false,
            "vertical": { "mode": "escalator" },
            "baro": {
                "raw_hpa": 1011.2,
                "filtered_hpa": 1011.1,
                "altitude_m": 3.5,
                "quarantined": false,
                "piston_spike_rejected": true,
                "transition_confirmed": false,
                "spikes_rejected_total": 4
            },
            "radio": {
                "source": "gnss_outdoor",
                "verdict": "accepted",
                "mahalanobis_d2": 1.25
            }
        }
        """
        let est = try KnzJSON.decode(Estimate.self, richJson)
        XCTAssertEqual(est.tier, "sensor")
        XCTAssertEqual(est.nodeId, 101)
        XCTAssertEqual(est.edgeId, 22)
        XCTAssertEqual(est.hypotheses, 14)
        XCTAssertEqual(est.vertical?.mode, "escalator")
        XCTAssertEqual(est.baro?.filteredHpa ?? 0, 1011.1, accuracy: 1e-4)
        XCTAssertEqual(est.baro?.pistonSpikeRejected, true)
        XCTAssertEqual(est.baro?.spikesRejectedTotal, 4)
        XCTAssertEqual(est.radio?.verdict, "accepted")
        XCTAssertEqual(est.radio?.mahalanobisD2 ?? 0, 1.25, accuracy: 1e-4)

        // Minimal legacy payload must still decode cleanly with nil telemetry.
        let minimal = try KnzJSON.decode(Estimate.self, #"{"xyz":[0,0,0],"seq":1}"#)
        XCTAssertNil(minimal.nodeId)
        XCTAssertNil(minimal.vertical)
        XCTAssertNil(minimal.baro)
        XCTAssertNil(minimal.radio)
    }

    func testRecordsAdditiveThermalAndMemoryTelemetryInHeaderAndSnapshots() throws {
        let tempDir = FileManager.default.temporaryDirectory
            .appendingPathComponent("knz-field-trace-thermal-\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: tempDir) }

        var wallMs: Int64 = 1_700_000_010_000
        var monoMs: Int64 = 10_000
        var currentTelemetry = SystemTelemetrySnapshot(
            thermalTier: 1,
            lowPowerMode: false,
            availMemMb: 512
        )
        let recorder = FieldTraceRecorder(
            tracesDir: tempDir,
            unixMs: { wallMs },
            monotonicMs: { monoMs },
            telemetryProvider: { currentTelemetry }
        )

        XCTAssertNotNil(recorder.start(stationId: "synthetic-station", packageGeneration: 4, liveSensorsActive: true))

        monoMs += 300
        wallMs += 300
        currentTelemetry = SystemTelemetrySnapshot(
            thermalTier: 2,
            lowPowerMode: true,
            availMemMb: 384
        )
        recorder.recordEngineSnapshot(EngineSnapshotSample(phase: "navigating"), force: true)

        monoMs += 300
        wallMs += 300
        currentTelemetry = SystemTelemetrySnapshot(
            thermalTier: 2,
            lowPowerMode: true,
            availMemMb: -1
        )
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase: "navigating",
                thermalTier: 3,
                lowPowerMode: false,
                availMemMb: -5
            ),
            force: true
        )

        guard let url = recorder.stop() else {
            XCTFail("Expected trace file URL")
            return
        }
        let content = try String(contentsOf: url, encoding: .utf8)
        let lines = content.split(separator: "\n", omittingEmptySubsequences: true)
        XCTAssertEqual(lines.count, 4)
        let parsed: [[String: Any]] = try lines.map { line in
            (try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any]) ?? [:]
        }

        let header = parsed[0]
        XCTAssertEqual(header["schema"] as? String, FieldTraceRecorder.schema)
        XCTAssertEqual(header["thermal_tier"] as? Int, 1)
        XCTAssertEqual(header["low_power_mode"] as? Bool, false)
        XCTAssertEqual(header["avail_mem_mb"] as? Int, 512)

        let snap1 = parsed[1]
        XCTAssertEqual(snap1["thermal_tier"] as? Int, 2)
        XCTAssertEqual(snap1["low_power_mode"] as? Bool, true)
        XCTAssertEqual(snap1["avail_mem_mb"] as? Int, 384)

        let snap2 = parsed[2]
        XCTAssertEqual(snap2["thermal_tier"] as? Int, 3)
        XCTAssertEqual(snap2["low_power_mode"] as? Bool, false)
        XCTAssertNil(snap2["avail_mem_mb"])
    }
}

private final class TrackingSensorCollector: SensorCollecting {
    weak var delegate: SensorCollectorDelegate?
    private(set) var isActive = false
    weak var attachedSink: FieldTraceRawSink?

    func start() { isActive = true }
    func stop() { isActive = false }
    func setTraceSink(_ sink: FieldTraceRawSink?) { attachedSink = sink }
}
