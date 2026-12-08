import CoreLocation
import CoreMotion
import Foundation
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
                    "yaw_rel_deg": 90.0,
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
        XCTAssertEqual(steps?.first?["yaw_rel_deg"] as? Double, 90.0)
        XCTAssertEqual(steps?.first?["pose_changed"] as? Bool, false)

        let baro = received["baro"] as? [[String: Any]]
        XCTAssertEqual(baro?.count, 1)
    }

    func testClockwiseYawOrientationFromAttitudeRad() {
        // CMAttitude.yaw is CCW around +Z: -pi/2 rad CCW = +90 deg CW.
        XCTAssertEqual(LiveSensorCollector.clockwiseYawDeg(fromAttitudeYawRad: 0.0), 0.0, accuracy: 0.001)
        XCTAssertEqual(LiveSensorCollector.clockwiseYawDeg(fromAttitudeYawRad: -.pi / 2.0), 90.0, accuracy: 0.001)
        XCTAssertEqual(LiveSensorCollector.clockwiseYawDeg(fromAttitudeYawRad: .pi / 2.0), 270.0, accuracy: 0.001)
        XCTAssertEqual(LiveSensorCollector.clockwiseYawDeg(fromAttitudeYawRad: .pi), 180.0, accuracy: 0.001)
    }

    func testPoseChangeDetects3DGravityFlips() {
        // Small jitter (< 40 deg) does not trigger pose change.
        XCTAssertFalse(LiveSensorCollector.didPoseChange(
            prev: (x: 0.0, y: 0.0, z: -1.0),
            curr: (x: 0.2, y: 0.0, z: -0.98)
        ))
        // 180 deg flip in X/Y plane (z unchanged at 0) MUST trigger pose change.
        XCTAssertTrue(LiveSensorCollector.didPoseChange(
            prev: (x: 1.0, y: 0.0, z: 0.0),
            curr: (x: -1.0, y: 0.0, z: 0.0)
        ))
        // 90 deg portrait -> flat shift triggers pose change.
        XCTAssertTrue(LiveSensorCollector.didPoseChange(
            prev: (x: 0.0, y: -1.0, z: 0.0),
            curr: (x: 0.0, y: 0.0, z: -1.0)
        ))
    }

    func testBootTimeToEpochMsConversion() {
        let nowEpochS: TimeInterval = 1_700_000_000.0
        let uptimeS: TimeInterval = 12_345.0
        let sampleBootS: TimeInterval = 12_344.5
        let epochMs = LiveSensorCollector.bootTimeToEpochMs(
            sampleBootS,
            nowEpochS: nowEpochS,
            systemUptimeS: uptimeS
        )
        XCTAssertEqual(epochMs, Int64(1_699_999_999_500))
    }

    func testPedometerCumulativeStepDeltaAndClampedStride() {
        let first = LiveSensorCollector.pedometerStepDelta(
            cumulativeSteps: 3,
            lastCumulativeSteps: 0,
            cumulativeDistanceM: 2.1,
            lastCumulativeDistanceM: 0.0
        )
        XCTAssertEqual(first.deltaSteps, 3)
        XCTAssertEqual(first.stepLengthM, 0.7, accuracy: 0.001)

        // Coalesced callback with no new steps emits 0 steps.
        let zero = LiveSensorCollector.pedometerStepDelta(
            cumulativeSteps: 3,
            lastCumulativeSteps: 3,
            cumulativeDistanceM: 2.1,
            lastCumulativeDistanceM: 2.1
        )
        XCTAssertEqual(zero.deltaSteps, 0)

        // Extreme distance clamps stride length to [0.35, 1.2].
        let longStride = LiveSensorCollector.pedometerStepDelta(
            cumulativeSteps: 5,
            lastCumulativeSteps: 3,
            cumulativeDistanceM: 12.1,
            lastCumulativeDistanceM: 2.1
        )
        XCTAssertEqual(longStride.deltaSteps, 2)
        XCTAssertEqual(longStride.stepLengthM, 1.2, accuracy: 0.001)

        let shortStride = LiveSensorCollector.pedometerStepDelta(
            cumulativeSteps: 7,
            lastCumulativeSteps: 5,
            cumulativeDistanceM: 12.3,
            lastCumulativeDistanceM: 12.1
        )
        XCTAssertEqual(shortStride.deltaSteps, 2)
        XCTAssertEqual(shortStride.stepLengthM, 0.35, accuracy: 0.001)
    }

    func testCompassHeadingHandling() {
        // Negative accuracy -> invalid heading -> 180 deg uncertainty, heading_true = false.
        let invalid = LiveSensorCollector.compassHeading(trueHeading: -1, magneticHeading: 90, headingAccuracy: -1)
        XCTAssertEqual(invalid.headingDeg, 0.0)
        XCTAssertEqual(invalid.accuracyDeg, 180.0)
        XCTAssertFalse(invalid.isTrue)

        // Valid true heading sets heading_true = true.
        let trueH = LiveSensorCollector.compassHeading(trueHeading: 123.5, magneticHeading: 130.0, headingAccuracy: 12.0)
        XCTAssertEqual(trueH.headingDeg, 123.5)
        XCTAssertEqual(trueH.accuracyDeg, 12.0)
        XCTAssertTrue(trueH.isTrue)

        // Magnetic-only heading (trueHeading < 0) sets heading_true = false.
        let magH = LiveSensorCollector.compassHeading(trueHeading: -1.0, magneticHeading: 215.0, headingAccuracy: 20.0)
        XCTAssertEqual(magH.headingDeg, 215.0)
        XCTAssertEqual(magH.accuracyDeg, 20.0)
        XCTAssertFalse(magH.isTrue)
    }

    func testMagneticFieldMagnitudeUt() {
        let normal = LiveSensorCollector.magneticFieldMagnitudeUt(x: 30.0, y: 0.0, z: 40.0)
        XCTAssertNotNil(normal)
        XCTAssertEqual(normal ?? 0.0, 50.0, accuracy: 0.001)

        let spike = LiveSensorCollector.magneticFieldMagnitudeUt(x: 80.0, y: -60.0, z: 0.0)
        XCTAssertNotNil(spike)
        XCTAssertEqual(spike ?? 0.0, 100.0, accuracy: 0.001)

        XCTAssertNil(LiveSensorCollector.magneticFieldMagnitudeUt(x: 0.0, y: 0.0, z: 0.0))
        XCTAssertNil(LiveSensorCollector.magneticFieldMagnitudeUt(x: .nan, y: 10.0, z: 20.0))
    }

    func testRadioEntryClassifiesAppleIndoorAndForwardsFloorAndCourse() {
        let indoor = LiveSensorCollector.radioEntry(
            timestampMs: 4000,
            lon: 139.7,
            lat: 35.6,
            horizontalAccuracy: 5.0,
            floorLevel: 1,
            course: 135.0,
            courseAccuracy: 12.0
        )
        XCTAssertEqual(indoor?["source"] as? String, "apple_indoor")
        XCTAssertEqual(indoor?["floor_level"] as? Int, 1)
        XCTAssertEqual(indoor?["heading_deg"] as? Double ?? -1.0, 135.0, accuracy: 0.001)

        let outdoor = LiveSensorCollector.radioEntry(
            timestampMs: 4500,
            lon: 139.7,
            lat: 35.6,
            horizontalAccuracy: 12.0,
            floorLevel: nil,
            course: -1.0,
            courseAccuracy: -1.0
        )
        XCTAssertEqual(outdoor?["source"] as? String, "gnss_outdoor")
        XCTAssertNil(outdoor?["floor_level"])
        XCTAssertNil(outdoor?["heading_deg"])

        let poorAccuracy = LiveSensorCollector.radioEntry(
            timestampMs: 5000,
            lon: 139.7,
            lat: 35.6,
            horizontalAccuracy: 45.0,
            floorLevel: 0,
            course: 90.0,
            courseAccuracy: 10.0
        )
        XCTAssertNil(poorAccuracy)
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
        let result = Str.arrivedOnFloor(floorName)
        XCTAssertEqual(result.en, "Arrived on 2F")
        XCTAssertEqual(result.ja, "2Fに到着")
    }

    func testFixSheetStrings() {
        XCTAssertEqual(Str.fixMyLocation.en, "Fix my location")
        XCTAssertEqual(Str.fixMyLocation.ja, "現在地を修正する")
        XCTAssertEqual(Str.fixSheetTitle.en, "Fix location")
        XCTAssertEqual(Str.fixSheetHint.en, "Tap a nearby exit, gate, or landmark")
    }

    func testSessionQueueSerializesAndCompletesOnMainThread() {
        final class EchoCaller: JSONCaller {
            func call(_ method: String, _ payload: String) throws -> String {
                "{\"method\":\"\(method)\"}"
            }
        }
        let queue = SessionQueue(session: EchoCaller())
        let syncOut = try? queue.callSync("position.estimate", "")
        XCTAssertEqual(syncOut, "{\"method\":\"position.estimate\"}")

        let exp = expectation(description: "async completion on main thread")
        queue.callAsync("position.sensors", "{}") { result in
            XCTAssertTrue(Thread.isMainThread)
            if case .success(let value) = result {
                XCTAssertEqual(value, "{\"method\":\"position.sensors\"}")
            } else {
                XCTFail("Expected success")
            }
            exp.fulfill()
        }
        waitForExpectations(timeout: 2.0)
    }

    func testSessionQueueCloseDrainsInFlightCallsBeforeClosingSession() {
        final class BlockingCaller: JSONCaller {
            let started = DispatchSemaphore(value: 0)
            let release = DispatchSemaphore(value: 0)
            var callFinished = false
            var closedAfterCallFinished = false

            func call(_ method: String, _ payload: String) throws -> String {
                started.signal()
                release.wait()
                callFinished = true
                return "{}"
            }
        }

        let caller = BlockingCaller()
        let queue = SessionQueue(session: caller, onClose: {
            caller.closedAfterCallFinished = caller.callFinished
        })

        let asyncDone = expectation(description: "in-flight async call completes")
        queue.callAsync("position.sensors", "{}") { _ in
            asyncDone.fulfill()
        }

        XCTAssertEqual(caller.started.wait(timeout: .now() + 2.0), .success)
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.05) {
            caller.release.signal()
        }

        // close() must wait for the in-flight callAsync block to finish before running onClose.
        queue.close()
        XCTAssertTrue(caller.closedAfterCallFinished)
        XCTAssertThrowsError(try queue.callSync("position.estimate", ""))
        waitForExpectations(timeout: 2.0)
    }

    func testElevatorImpulseDetectorTriggersOnSmoothPulseAndRejectsWalking() {
        // 1) Smooth 0.6 m/s^2 x 0.8 s elevator start pulse at 50 Hz triggers exactly once.
        var detector = LiveSensorCollector.ElevatorImpulseDetector()
        var triggers = 0
        for k in 0...50 {
            let ts = Int64(k * 20)
            let accel = ts <= 800 ? 0.6 : 0.0
            if detector.update(timestampMs: ts, verticalLinAccelMps2: accel) {
                triggers += 1
            }
        }
        XCTAssertEqual(triggers, 1, "Smooth 0.6 m/s^2 x 0.8 s elevator pulse must trigger once")

        // Cooldown prevents re-triggering within 1 500 ms, then allows a deceleration stop pulse.
        var stopTriggers = 0
        for k in 51...250 {
            let ts = Int64(k * 20)
            // Wait until t = 3 000 ms (past 1 500 ms cooldown), then smooth -0.6 m/s^2 x 0.8 s stop pulse.
            let accel = (ts >= 3_000 && ts <= 3_800) ? -0.6 : 0.0
            if detector.update(timestampMs: ts, verticalLinAccelMps2: accel) {
                stopTriggers += 1
            }
        }
        XCTAssertEqual(stopTriggers, 1, "Deceleration stop pulse after cooldown must trigger once")

        // 2) Rhythmic 2 Hz walking footsteps (+/-3 m/s^2, 150 ms peaks) MUST NOT trigger (with or without noteStep).
        var walkNoStep = LiveSensorCollector.ElevatorImpulseDetector()
        var walkWithStep = LiveSensorCollector.ElevatorImpulseDetector()
        var falseTriggersNoStep = 0
        var falseTriggersWithStep = 0
        for k in 0...300 {
            let ts = Int64(k * 20)
            let phaseMs = ts % 500
            let accel: Double
            if phaseMs < 150 {
                accel = 3.0
            } else if phaseMs < 300 {
                accel = -3.0
            } else {
                accel = 0.0
            }
            if phaseMs == 0 {
                walkWithStep.noteStep(atMs: ts)
            }
            if walkNoStep.update(timestampMs: ts, verticalLinAccelMps2: accel) {
                falseTriggersNoStep += 1
            }
            if walkWithStep.update(timestampMs: ts, verticalLinAccelMps2: accel) {
                falseTriggersWithStep += 1
            }
        }
        XCTAssertEqual(falseTriggersNoStep, 0, "Rhythmic 2 Hz +/-3 m/s^2 walking peaks must not trigger")
        XCTAssertEqual(falseTriggersWithStep, 0, "Stepping must suppress elevator impulse detection")

        // 3) Sustained gentle acceleration during active stepping is suppressed by the 1 000 ms quiet window.
        var steppingDetector = LiveSensorCollector.ElevatorImpulseDetector()
        steppingDetector.noteStep(atMs: 500)
        var suppressed = 0
        for k in 0...60 {
            let ts = Int64(500 + k * 20)
            if ts % 500 == 0 {
                steppingDetector.noteStep(atMs: ts)
            }
            if steppingDetector.update(timestampMs: ts, verticalLinAccelMps2: 0.7) {
                suppressed += 1
            }
        }
        XCTAssertEqual(suppressed, 0, "Recent walking steps within 1 000 ms must suppress impulse")

        // 4) Pending impulse TTL expires after 5 000 ms if no batch flushes, and consumes once within TTL.
        var pendingMs: Int64? = 10_000
        XCTAssertFalse(
            LiveSensorCollector.ElevatorImpulseDetector.consumePending(pendingMs: &pendingMs, nowMs: 12_000, hasBatch: false)
        )
        XCTAssertEqual(pendingMs, 10_000)
        XCTAssertTrue(
            LiveSensorCollector.ElevatorImpulseDetector.consumePending(pendingMs: &pendingMs, nowMs: 14_500, hasBatch: true)
        )
        XCTAssertNil(pendingMs)

        var staleMs: Int64? = 10_000
        XCTAssertFalse(
            LiveSensorCollector.ElevatorImpulseDetector.consumePending(pendingMs: &staleMs, nowMs: 15_500, hasBatch: true)
        )
        XCTAssertNil(staleMs, "Stale impulse older than 5 000 ms must expire without emitting")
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

    func testCoalescedStepsDistributedEvenlyWithin2sInterval() {
        let endMs: Int64 = 10_000
        let lastPedometerEndMs: Int64 = 8_000
        let maxEmittedTs: Int64 = 8_500

        let timestamps = LiveSensorCollector.distributeStepTimestamps(
            deltaSteps: 4,
            endMs: endMs,
            lastPedometerEndMs: lastPedometerEndMs,
            maxEmittedTimestampMs: maxEmittedTs
        )

        XCTAssertEqual(timestamps, [8_500, 9_000, 9_500, 10_000])
        for i in 1..<timestamps.count {
            XCTAssertGreaterThan(timestamps[i], timestamps[i - 1], "Timestamps must be monotonically increasing")
            XCTAssertEqual(timestamps[i] - timestamps[i - 1], 500, "2 s batch of 4 steps must preserve 500 ms cadence")
        }
        for ts in timestamps {
            XCTAssertGreaterThanOrEqual(ts, maxEmittedTs - 3_400, "Timestamps must respect step reorder tolerance")
            XCTAssertLessThanOrEqual(ts, endMs)
        }
        XCTAssertEqual(timestamps.last, endMs)
    }

    func testThreeSecondPedometerBatchPreservesRealisticCadenceWithinReorderWindow() {
        // 3 s CMPedometer batch of 5 steps arriving after CMAltimeter already moved maxEmittedTimestampMs to 13_000.
        let timestamps = LiveSensorCollector.distributeStepTimestamps(
            deltaSteps: 5,
            endMs: 13_000,
            lastPedometerEndMs: 10_000,
            maxEmittedTimestampMs: 13_000
        )
        XCTAssertEqual(timestamps, [10_600, 11_200, 11_800, 12_400, 13_000])
        for ts in timestamps {
            XCTAssertGreaterThanOrEqual(ts, 13_000 - 3_500)
        }

        // Long idle gap (10 s since last pedometer callback) clamps to <= 3 500 ms window.
        let clamped = LiveSensorCollector.distributeStepTimestamps(
            deltaSteps: 5,
            endMs: 20_000,
            lastPedometerEndMs: 10_000,
            maxEmittedTimestampMs: 20_000
        )
        XCTAssertEqual(clamped.count, 5)
        XCTAssertGreaterThanOrEqual(clamped[0], 20_000 - 3_400)
        XCTAssertEqual(clamped.last, 20_000)
    }

    func testMotionRingBufferPerStepHistoricalYawAcross90DegTurn() {
        var ring = LiveSensorCollector.MotionRingBuffer()
        let portrait = (x: 0.0, y: -1.0, z: 0.0)
        let flat = (x: 0.0, y: 0.0, z: -1.0)
        // Populate 3 seconds at 50 Hz (151 samples): walking North (0 deg) until 11_500,
        // then turned 90 deg East (90 deg) and lowered phone flat for 11_520..13_000.
        for k in 0...150 {
            let ts = Int64(10_000 + k * 20)
            let afterTurn = ts > 11_500
            ring.append(
                LiveSensorCollector.MotionRingSample(
                    timestampMs: ts,
                    yawRelDeg: afterTurn ? 90.0 : 0.0,
                    gravity: afterTurn ? flat : portrait
                )
            )
        }

        let fallback = LiveSensorCollector.MotionRingSample(
            timestampMs: 13_000,
            yawRelDeg: 90.0,
            gravity: flat
        )
        let resolved = LiveSensorCollector.resolvePerStepMotion(
            stepTimestamps: [10_750, 11_500, 12_250, 13_000],
            ring: ring,
            fallback: fallback,
            initialGravity: portrait
        )

        XCTAssertEqual(resolved.entries.count, 4)
        XCTAssertEqual(resolved.entries[0].yawRelDeg ?? -1.0, 0.0, accuracy: 0.01)
        XCTAssertFalse(resolved.entries[0].poseChanged)
        XCTAssertEqual(resolved.entries[1].yawRelDeg ?? -1.0, 0.0, accuracy: 0.01)
        XCTAssertFalse(resolved.entries[1].poseChanged)
        XCTAssertEqual(resolved.entries[2].yawRelDeg ?? -1.0, 90.0, accuracy: 0.01)
        XCTAssertTrue(resolved.entries[2].poseChanged, "Pose change must land on the exact step where gravity flipped")
        XCTAssertEqual(resolved.entries[3].yawRelDeg ?? -1.0, 90.0, accuracy: 0.01)
        XCTAssertFalse(resolved.entries[3].poseChanged)

        // Lookup outside +/-500 ms falls back cleanly to latest snapshot.
        let miss = LiveSensorCollector.lookupMotionSample(atMs: 5_000, in: ring, fallback: fallback)
        XCTAssertEqual(miss?.timestampMs, 13_000)

        // Wrap-around past defaultCapacity (250) keeps newest 250 samples.
        for k in 151...300 {
            let ts = Int64(10_000 + k * 20)
            ring.append(
                LiveSensorCollector.MotionRingSample(
                    timestampMs: ts,
                    yawRelDeg: 180.0,
                    gravity: flat
                )
            )
        }
        XCTAssertEqual(ring.count, LiveSensorCollector.MotionRingBuffer.defaultCapacity)
        let latest = LiveSensorCollector.lookupMotionSample(atMs: 16_000, in: ring)
        XCTAssertEqual(latest?.yawRelDeg ?? -1.0, 180.0, accuracy: 0.01)
    }

    func testZaruBiasTrackerLearns3AxisBiasAcrossOrientationsAndGuardsSampleGaps() {
        // Verify all 4 carry orientations:
        // 1) Flat face-up: g = (0, 0, -1), u_up = (0, 0, +1) -> bz = +0.01 causes +0.01 rad/s CCW yaw drift.
        // 2) Upright portrait: g = (0, -1, 0), u_up = (0, +1, 0) -> by = +0.01 causes +0.01 rad/s CCW yaw drift (bz does not).
        // 3) Tilted handheld (45 deg): g = (0, -s, -s), u_up = (0, +s, +s) -> b = (0, 0.01, 0.01) causes +0.01414 rad/s CCW yaw drift.
        // 4) Flat face-down: g = (0, 0, +1), u_up = (0, 0, -1) -> bz = +0.01 causes -0.01 rad/s CCW yaw drift.
        let s = sqrt(0.5)
        let cases: [(
            name: String,
            gravity: (x: Double, y: Double, z: Double),
            bias: (x: Double, y: Double, z: Double),
            expectedWorldCcwDriftRadS: Double
        )] = [
            ("flat face-up", (0.0, 0.0, -1.0), (0.0, 0.0, 0.01), 0.01),
            ("upright portrait", (0.0, -1.0, 0.0), (0.0, 0.01, 0.008), 0.01),
            ("tilted handheld", (0.0, -s, -s), (0.0, 0.01, 0.01), 0.02 * s),
            ("flat face-down", (0.0, 0.0, 1.0), (0.0, 0.0, 0.01), -0.01),
        ]

        for testCase in cases {
            var tracker = LiveSensorCollector.ZaruBiasTracker()
            var rawAttitudeYawRad = 0.0

            // Stationary for 6 s at 50 Hz: bias stays 0 before 1.5 s, then converges toward true body bias.
            for k in 0...300 {
                let ts = Int64(k * 20)
                if k > 0 {
                    rawAttitudeYawRad += testCase.expectedWorldCcwDriftRadS * 0.02
                }
                tracker.update(
                    timestampMs: ts,
                    gx: testCase.bias.x,
                    gy: testCase.bias.y,
                    gz: testCase.bias.z,
                    gravity: testCase.gravity
                )
                if ts < 1_500 {
                    XCTAssertEqual(tracker.biasXRadS, 0.0, accuracy: 1e-9, "\(testCase.name): wait >= 1.5 s")
                    XCTAssertEqual(tracker.biasYRadS, 0.0, accuracy: 1e-9, "\(testCase.name): wait >= 1.5 s")
                    XCTAssertEqual(tracker.biasZRadS, 0.0, accuracy: 1e-9, "\(testCase.name): wait >= 1.5 s")
                }
            }
            XCTAssertEqual(tracker.biasXRadS, testCase.bias.x, accuracy: 0.001, testCase.name)
            XCTAssertEqual(tracker.biasYRadS, testCase.bias.y, accuracy: 0.001, testCase.name)
            XCTAssertEqual(tracker.biasZRadS, testCase.bias.z, accuracy: 0.001, testCase.name)

            // Next 10 s stationary: corrected clockwise yaw stays stable while raw yaw drifts > 5 deg.
            let correctedBefore = LiveSensorCollector.clockwiseYawDeg(
                fromAttitudeYawRad: rawAttitudeYawRad - tracker.cumulativeDriftRad
            )
            let rawBefore = LiveSensorCollector.clockwiseYawDeg(fromAttitudeYawRad: rawAttitudeYawRad)
            for k in 301...800 {
                let ts = Int64(k * 20)
                rawAttitudeYawRad += testCase.expectedWorldCcwDriftRadS * 0.02
                tracker.update(
                    timestampMs: ts,
                    gx: testCase.bias.x,
                    gy: testCase.bias.y,
                    gz: testCase.bias.z,
                    gravity: testCase.gravity
                )
            }
            let correctedAfter = LiveSensorCollector.clockwiseYawDeg(
                fromAttitudeYawRad: rawAttitudeYawRad - tracker.cumulativeDriftRad
            )
            let rawAfter = LiveSensorCollector.clockwiseYawDeg(fromAttitudeYawRad: rawAttitudeYawRad)
            let correctedDrift = abs(correctedAfter - correctedBefore)
            let wrappedCorrectedDrift = min(correctedDrift, 360.0 - correctedDrift)
            let rawDrift = abs(rawAfter - rawBefore)
            let wrappedRawDrift = min(rawDrift, 360.0 - rawDrift)
            XCTAssertGreaterThan(wrappedRawDrift, 5.0, "\(testCase.name): raw yaw should drift > 5 deg")
            XCTAssertLessThan(wrappedCorrectedDrift, 0.3, "\(testCase.name): ZARU must cancel yaw drift")
        }

        // Walking suppresses ZARU bias updates even when |omega| < 0.03 rad/s.
        var walkTracker = LiveSensorCollector.ZaruBiasTracker()
        let flatUp = (x: 0.0, y: 0.0, z: -1.0)
        for k in 0...300 {
            walkTracker.update(timestampMs: Int64(k * 20), gx: 0.0, gy: 0.0, gz: 0.01, gravity: flatUp)
        }
        let biasBeforeWalk = walkTracker.biasZRadS
        walkTracker.noteStep(atMs: Int64(300 * 20))
        for k in 301...500 {
            let ts = Int64(k * 20)
            if ts % 500 == 0 {
                walkTracker.noteStep(atMs: ts)
            }
            walkTracker.update(timestampMs: ts, gx: 0.0, gy: 0.0, gz: -0.02, gravity: flatUp)
        }
        XCTAssertEqual(walkTracker.biasZRadS, biasBeforeWalk, accuracy: 1e-9, "Steps must suppress ZARU bias updates")

        // A 1.6 s delivery stall (> 250 ms gap) must NOT fake a stationary window.
        var gapTracker = LiveSensorCollector.ZaruBiasTracker()
        gapTracker.update(timestampMs: 1_000, gx: 0.0, gy: 0.0, gz: 0.015, gravity: flatUp)
        gapTracker.update(timestampMs: 2_600, gx: 0.0, gy: 0.0, gz: 0.015, gravity: flatUp)
        XCTAssertEqual(gapTracker.biasZRadS, 0.0, accuracy: 1e-9, "Stalled delivery gap must reset stationary window")

        // Bias clamps each axis to +/-0.02 rad/s even if stationary rate is 0.025 (< 0.03 norm threshold).
        var clampTracker = LiveSensorCollector.ZaruBiasTracker()
        for k in 0...500 {
            clampTracker.update(timestampMs: Int64(k * 20), gx: 0.0, gy: 0.0, gz: 0.025, gravity: flatUp)
        }
        XCTAssertLessThanOrEqual(clampTracker.biasZRadS, 0.02 + 1e-9)
    }

    func testCalibratedMagneticFieldMagnitudeOmitsUncalibrated() {
        // Raw uncalibrated field (e.g. .xArbitraryZVertical or CLHeading hard-iron offset) returns nil.
        XCTAssertNil(
            LiveSensorCollector.calibratedMagneticFieldMagnitudeUt(
                accuracy: .uncalibrated,
                x: 60.0,
                y: 80.0,
                z: 0.0
            )
        )
        // Calibrated CoreMotion magnetic field returns valid |B| in uT.
        let low = LiveSensorCollector.calibratedMagneticFieldMagnitudeUt(
            accuracy: .low,
            x: 30.0,
            y: 0.0,
            z: 40.0
        )
        XCTAssertEqual(low ?? 0.0, 50.0, accuracy: 0.001)
        let high = LiveSensorCollector.calibratedMagneticFieldMagnitudeUt(
            accuracy: .high,
            x: 0.0,
            y: 46.0,
            z: 0.0
        )
        XCTAssertEqual(high ?? 0.0, 46.0, accuracy: 0.001)
    }

    func testLocationStatusMapsReducedAccuracyAndDeniedAuthorization() {
        XCTAssertEqual(
            LiveSensorCollector.locationStatus(authorization: .authorizedWhenInUse, accuracy: .fullAccuracy),
            .authorizedFull
        )
        XCTAssertEqual(
            LiveSensorCollector.locationStatus(authorization: .authorizedWhenInUse, accuracy: .reducedAccuracy),
            .authorizedReducedAccuracy
        )
        XCTAssertEqual(
            LiveSensorCollector.locationStatus(authorization: .authorizedAlways, accuracy: .reducedAccuracy),
            .authorizedReducedAccuracy
        )
        XCTAssertEqual(
            LiveSensorCollector.locationStatus(authorization: .denied, accuracy: .reducedAccuracy),
            .denied
        )
        XCTAssertEqual(
            LiveSensorCollector.locationStatus(authorization: .restricted, accuracy: .reducedAccuracy),
            .denied
        )
        XCTAssertEqual(
            LiveSensorCollector.locationStatus(authorization: .notDetermined, accuracy: .fullAccuracy),
            .notDetermined
        )
    }

    func testVerticalLinearAccelProjectsUpwardAcrossOrientations() {
        // Flat face-up: CoreMotion gravity points (0, 0, -1); lifting upward gives userAcceleration = -a_kin = (0, 0, -0.5) -> +0.5 g.
        let flatUp = LiveSensorCollector.verticalLinearAccelG(
            userAccel: (x: 0.0, y: 0.0, z: -0.5),
            gravity: (x: 0.0, y: 0.0, z: -1.0)
        )
        XCTAssertEqual(flatUp, 0.5, accuracy: 1e-5)

        // Upside-down: CoreMotion gravity points (0, 0, +1); lifting upward gives userAcceleration = -a_kin = (0, 0, +0.5) -> +0.5 g.
        let invertedUp = LiveSensorCollector.verticalLinearAccelG(
            userAccel: (x: 0.0, y: 0.0, z: 0.5),
            gravity: (x: 0.0, y: 0.0, z: 1.0)
        )
        XCTAssertEqual(invertedUp, 0.5, accuracy: 1e-5)

        // Zero gravity returns 0 cleanly without NaN.
        let zeroG = LiveSensorCollector.verticalLinearAccelG(
            userAccel: (x: 0.0, y: 0.0, z: 0.2),
            gravity: (x: 0.0, y: 0.0, z: 0.0)
        )
        XCTAssertEqual(zeroG, 0.0, accuracy: 1e-6)
    }
}

private final class FlushReceiver: SensorCollectorDelegate {
    var payloads: [[String: Any]] = []

    func sensorCollector(_ collector: any SensorCollecting, didFlush payload: [String: Any]) {
        payloads.append(payload)
    }
}
