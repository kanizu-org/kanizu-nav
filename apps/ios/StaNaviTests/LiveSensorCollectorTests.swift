import XCTest
@testable import StaNavi

final class FakeSensorCollector: SensorCollecting {
    weak var delegate: SensorCollectorDelegate?
    private(set) var isActive = false
    var flushedPayloads: [[String: Any]] = []

    func start() { isActive = true }
    func stop() { isActive = false }

    func simulateFlush(_ payload: [String: Any]) {
        delegate?.sensorCollector(self, didFlush: payload)
    }
}

final class LiveSensorCollectorTests: XCTestCase {
    func testFakeSensorCollectorStartStop() {
        let collector = FakeSensorCollector()
        XCTAssertFalse(collector.isActive)
        collector.start()
        XCTAssertTrue(collector.isActive)
        collector.stop()
        XCTAssertFalse(collector.isActive)
    }

    func testFakeSensorCollectorDelegateReceivesFlush() {
        let collector = FakeSensorCollector()
        let receiver = FlushReceiver()
        collector.delegate = receiver
        collector.start()

        let payload: [String: Any] = [
            "steps": [
                [
                    "timestamp_ms": Int64(1000),
                    "step_length_m": 0.7,
                    "heading_deg": 45.0,
                    "heading_accuracy_deg": 15.0,
                    "yaw_rel_deg": 3.5,
                    "pose_changed": false,
                ] as [String: Any]
            ],
            "baro": [
                ["timestamp_ms": Int64(1100), "pressure_hpa": 1005.0] as [String: Any]
            ],
        ]
        collector.simulateFlush(payload)
        XCTAssertEqual(receiver.payloads.count, 1)

        let received = receiver.payloads[0]
        let steps = received["steps"] as? [[String: Any]]
        XCTAssertEqual(steps?.count, 1)
        XCTAssertEqual(steps?.first?["yaw_rel_deg"] as? Double, 3.5)
        XCTAssertEqual(steps?.first?["pose_changed"] as? Bool, false)

        let baro = received["baro"] as? [[String: Any]]
        XCTAssertEqual(baro?.count, 1)
    }

    func testBarometerFallbackGraceful() {
        let collector = FakeSensorCollector()
        let receiver = FlushReceiver()
        collector.delegate = receiver
        collector.start()

        let payload: [String: Any] = [
            "steps": [
                ["timestamp_ms": Int64(2000), "step_length_m": 0.7, "heading_deg": 90.0] as [String: Any]
            ],
        ]
        collector.simulateFlush(payload)
        XCTAssertEqual(receiver.payloads.count, 1)
        XCTAssertNil(receiver.payloads[0]["baro"])
    }

    func testGnssOutdoorGating() {
        let collector = FakeSensorCollector()
        let receiver = FlushReceiver()
        collector.delegate = receiver
        collector.start()

        let goodGnss: [String: Any] = [
            "radio": [
                ["timestamp_ms": Int64(3000), "lon": 139.7, "lat": 35.6, "accuracy_m": 25.0, "source": "gnss_outdoor"] as [String: Any]
            ],
        ]
        collector.simulateFlush(goodGnss)
        XCTAssertEqual(receiver.payloads.count, 1)
        let radio = receiver.payloads[0]["radio"] as? [[String: Any]]
        XCTAssertEqual(radio?.count, 1)
        XCTAssertEqual(radio?.first?["source"] as? String, "gnss_outdoor")
    }

    func testArrivedOnFloorChipString() {
        let floorName = "2F"
        let result = Str.arrivedOnFloor(floor: floorName)
        XCTAssertEqual(result.en, "Arrived on 2F")
        XCTAssertEqual(result.ja, "2Fに到着")
    }

    func testFixSheetStrings() {
        XCTAssertEqual(Str.fixMyLocation.en, "Fix my location")
        XCTAssertEqual(Str.fixMyLocation.ja, "現在地を修正する")
        XCTAssertEqual(Str.fixSheetTitle.en, "Fix location")
        XCTAssertEqual(Str.fixSheetHint.en, "Tap a nearby exit, gate, or landmark")
    }
}

final class TripRecorderTests: XCTestCase {
    func testStartStopProducesFile() {
        let recorder = TripRecorder()
        recorder.start(stationId: "test-station", packageGeneration: 1)
        XCTAssertTrue(recorder.isRecording)

        recorder.recordSensors([
            "steps": [
                ["timestamp_ms": Int64(1000), "step_length_m": 0.7, "heading_deg": 45.0, "yaw_rel_deg": 3.0] as [String: Any]
            ],
            "baro": [
                ["timestamp_ms": Int64(1100), "pressure_hpa": 1005.0] as [String: Any]
            ],
        ])
        recorder.recordPin(levelId: "level-1f", timestamp: 2000)
        recorder.recordConfirmFloor(levelId: "level-2f", timestamp: 3000)

        let url = recorder.stop()
        XCTAssertNotNil(url)
        XCTAssertFalse(recorder.isRecording)

        guard let url else { return }
        let content = try? String(contentsOf: url, encoding: .utf8)
        XCTAssertNotNil(content)

        let lines = content?.split(separator: "\n") ?? []
        XCTAssertEqual(lines.count, 4)

        let header = try? JSONSerialization.jsonObject(with: Data(lines[0].utf8)) as? [String: Any]
        XCTAssertEqual(header?["schema"] as? String, "knztrip-v1")
        XCTAssertEqual(header?["station_id"] as? String, "test-station")

        let sensors = try? JSONSerialization.jsonObject(with: Data(lines[1].utf8)) as? [String: Any]
        XCTAssertEqual(sensors?["kind"] as? String, "sensors")
        let steps = sensors?["steps"] as? [[String: Any]]
        XCTAssertNotNil(steps)
        XCTAssertNil(steps?.first?["heading_accuracy_deg"], "heading_accuracy_deg should be redacted")

        let pin = try? JSONSerialization.jsonObject(with: Data(lines[2].utf8)) as? [String: Any]
        XCTAssertEqual(pin?["kind"] as? String, "pin")
        XCTAssertEqual(pin?["level_id"] as? String, "level-1f")

        let confirm = try? JSONSerialization.jsonObject(with: Data(lines[3].utf8)) as? [String: Any]
        XCTAssertEqual(confirm?["kind"] as? String, "confirm_floor")
        XCTAssertEqual(confirm?["level_id"] as? String, "level-2f")

        try? FileManager.default.removeItem(at: url)
    }

    func testCleanRoomRedactionOmitsBssids() {
        let recorder = TripRecorder()
        recorder.start(stationId: "redact-test", packageGeneration: 2)

        recorder.recordSensors([
            "steps": [
                [
                    "timestamp_ms": Int64(5000),
                    "step_length_m": 0.65,
                    "heading_deg": 90.0,
                    "heading_accuracy_deg": 20.0,
                    "yaw_rel_deg": 1.5,
                    "pose_changed": true,
                ] as [String: Any]
            ],
            "radio": [
                ["timestamp_ms": Int64(5500), "bssid": "aa:bb:cc:dd:ee:ff", "rssi": -65] as [String: Any]
            ],
        ])

        let url = recorder.stop()
        guard let url else { XCTFail("Expected file"); return }
        let content = try? String(contentsOf: url, encoding: .utf8)
        let lines = content?.split(separator: "\n") ?? []
        XCTAssertEqual(lines.count, 2)

        let sensors = try? JSONSerialization.jsonObject(with: Data(lines[1].utf8)) as? [String: Any]
        XCTAssertNil(sensors?["radio"], "Radio with raw BSSIDs must not be recorded")
        let steps = sensors?["steps"] as? [[String: Any]]
        XCTAssertEqual(steps?.first?["pose_changed"] as? Bool, true)
        XCTAssertEqual(steps?.first?["yaw_rel_deg"] as? Double, 1.5)
        XCTAssertNil(steps?.first?["heading_accuracy_deg"])

        try? FileManager.default.removeItem(at: url)
    }

    func testStopBeforeStartReturnsNil() {
        let recorder = TripRecorder()
        XCTAssertNil(recorder.stop())
        XCTAssertFalse(recorder.isRecording)
    }
}

private final class FlushReceiver: SensorCollectorDelegate {
    var payloads: [[String: Any]] = []

    func sensorCollector(_ collector: any SensorCollecting, didFlush payload: [String: Any]) {
        payloads.append(payload)
    }
}
