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
}

private final class TrackingSensorCollector: SensorCollecting {
    weak var delegate: SensorCollectorDelegate?
    private(set) var isActive = false
    weak var attachedSink: FieldTraceRawSink?

    func start() { isActive = true }
    func stop() { isActive = false }
    func setTraceSink(_ sink: FieldTraceRawSink?) { attachedSink = sink }
}
