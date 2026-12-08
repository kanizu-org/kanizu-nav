import CoreLocation
import CoreMotion
import Foundation

enum SensorLocationStatus: Equatable {
    case authorizedFull
    case authorizedReducedAccuracy
    case denied
    case notDetermined
}

protocol SensorCollectorDelegate: AnyObject {
    func sensorCollector(_ collector: any SensorCollecting, didFlush payload: [String: Any])
    func sensorCollector(_ collector: any SensorCollecting, didUpdateLocationStatus status: SensorLocationStatus)
}

extension SensorCollectorDelegate {
    func sensorCollector(_ collector: any SensorCollecting, didUpdateLocationStatus status: SensorLocationStatus) {}
}

protocol SensorCollecting: AnyObject {
    var delegate: SensorCollectorDelegate? { get set }
    var isActive: Bool { get }
    var locationStatus: SensorLocationStatus { get }
    func requestPermissionsIfNeeded()
    func start()
    func stop()
    func setTraceSink(_ sink: FieldTraceRawSink?)
}

extension SensorCollecting {
    var locationStatus: SensorLocationStatus { .authorizedFull }
    func requestPermissionsIfNeeded() {}
    func setTraceSink(_ sink: FieldTraceRawSink?) {}
}

/// Collects live PDR steps, magnetometer-free gyro yaw, 3D gravity pose shifts,
/// compass heading, barometer pressure, and outdoor GNSS fixes, flushing batched
/// payloads at 4 Hz for `position.sensors`.
///
/// All mutable collector state is confined to the main queue.
final class LiveSensorCollector: NSObject, SensorCollecting, CLLocationManagerDelegate {
    weak var delegate: SensorCollectorDelegate?
    private(set) var isActive = false

    private struct MotionSnapshot {
        var timestampMs: Int64
        var yawRelDeg: Double
        var gravity: (x: Double, y: Double, z: Double)
        var accelG: [Double]
        var gyroRadS: [Double]
        var magAccuracy: Int
        var calibratedMagFieldUt: Double?
    }

    struct MotionRingSample {
        let timestampMs: Int64
        let yawRelDeg: Double
        let gravity: (x: Double, y: Double, z: Double)
    }

    struct MotionRingBuffer {
        static let defaultCapacity = 250
        private var storage: [MotionRingSample?]
        private var writeIndex: Int = 0
        private(set) var count: Int = 0
        let capacity: Int

        init(capacity: Int = MotionRingBuffer.defaultCapacity) {
            let cap = max(1, capacity)
            self.capacity = cap
            self.storage = Array(repeating: nil, count: cap)
        }

        mutating func append(_ sample: MotionRingSample) {
            storage[writeIndex] = sample
            writeIndex = (writeIndex + 1) % capacity
            if count < capacity {
                count += 1
            }
        }

        mutating func removeAll() {
            for i in 0..<storage.count {
                storage[i] = nil
            }
            writeIndex = 0
            count = 0
        }

        func nearestSample(atMs targetMs: Int64, maxDeltaMs: Int64 = 500) -> MotionRingSample? {
            guard count > 0 else { return nil }
            var best: MotionRingSample?
            var bestDiff = Int64.max
            for i in 0..<count {
                guard let sample = storage[i] else { continue }
                let diff = sample.timestampMs >= targetMs
                    ? (sample.timestampMs - targetMs)
                    : (targetMs - sample.timestampMs)
                if diff <= maxDeltaMs && diff < bestDiff {
                    bestDiff = diff
                    best = sample
                }
            }
            return best
        }
    }

    /// Zero-Angular-Rate Update (ZARU) tracker for stationary 3-axis body-frame gyro bias estimation.
    ///
    /// CoreMotion `CMAttitude.yaw` is CCW around world vertical (`+Z_world` = UP), whereas
    /// `rotationRate` is in the device body frame and `dm.gravity` points DOWNWARD in the body frame
    /// (`u_up = -g_hat`). Projecting the learned body-frame bias `(bx, by, bz)` onto `u_up` yields
    /// `driftRateRadS = -(b · g_hat)` (CCW around world UP), whose integral `cumulativeDriftRad` is
    /// subtracted directly from `attitude.yaw` prior to clockwise degree conversion.
    struct ZaruBiasTracker {
        static let stationaryOmegaThresholdRadS: Double = 0.03
        static let stationaryMinDurationMs: Int64 = 1_500
        static let stepQuietWindowMs: Int64 = 1_500
        static let maxSampleGapMs: Int64 = 250
        static let maxBiasRadS: Double = 0.02
        static let emaAlpha: Double = 0.02

        private(set) var biasXRadS: Double = 0.0
        private(set) var biasYRadS: Double = 0.0
        private(set) var biasZRadS: Double = 0.0
        private(set) var cumulativeDriftRad: Double = 0.0
        private var lastTimestampMs: Int64?
        private var stationarySinceMs: Int64?
        private var lastStepMs: Int64?

        mutating func reset() {
            biasXRadS = 0.0
            biasYRadS = 0.0
            biasZRadS = 0.0
            cumulativeDriftRad = 0.0
            lastTimestampMs = nil
            stationarySinceMs = nil
            lastStepMs = nil
        }

        mutating func noteStep(atMs timestampMs: Int64) {
            if let prev = lastStepMs {
                lastStepMs = max(prev, timestampMs)
            } else {
                lastStepMs = timestampMs
            }
            stationarySinceMs = nil
        }

        @discardableResult
        mutating func update(
            timestampMs: Int64,
            gx: Double,
            gy: Double,
            gz: Double,
            gravity: (x: Double, y: Double, z: Double)
        ) -> Double {
            guard gx.isFinite, gy.isFinite, gz.isFinite,
                  gravity.x.isFinite, gravity.y.isFinite, gravity.z.isFinite else {
                stationarySinceMs = nil
                return cumulativeDriftRad
            }
            let gNorm = sqrt(gravity.x * gravity.x + gravity.y * gravity.y + gravity.z * gravity.z)
            guard gNorm.isFinite, gNorm > 1e-6 else {
                stationarySinceMs = nil
                return cumulativeDriftRad
            }

            var gapOk = true
            if let prev = lastTimestampMs {
                let dtMs = timestampMs - prev
                if dtMs <= 0 {
                    stationarySinceMs = nil
                    return cumulativeDriftRad
                }
                if dtMs > Self.maxSampleGapMs {
                    stationarySinceMs = nil
                    gapOk = false
                }
                let dtS = min(Double(dtMs) / 1000.0, 1.0)
                // CoreMotion gravity points DOWN, so world-up unit vector is -g_hat.
                let driftRateRadS = -((biasXRadS * gravity.x + biasYRadS * gravity.y + biasZRadS * gravity.z) / gNorm)
                cumulativeDriftRad += driftRateRadS * dtS
            }
            lastTimestampMs = timestampMs

            let omegaNorm = sqrt(gx * gx + gy * gy + gz * gz)
            let stepQuiet: Bool
            if let lastStep = lastStepMs {
                stepQuiet = (timestampMs - lastStep) >= Self.stepQuietWindowMs
            } else {
                stepQuiet = true
            }
            if gapOk && omegaNorm < Self.stationaryOmegaThresholdRadS && stepQuiet {
                if let since = stationarySinceMs {
                    if (timestampMs - since) >= Self.stationaryMinDurationMs {
                        let nextX = biasXRadS + Self.emaAlpha * (gx - biasXRadS)
                        let nextY = biasYRadS + Self.emaAlpha * (gy - biasYRadS)
                        let nextZ = biasZRadS + Self.emaAlpha * (gz - biasZRadS)
                        biasXRadS = min(max(nextX, -Self.maxBiasRadS), Self.maxBiasRadS)
                        biasYRadS = min(max(nextY, -Self.maxBiasRadS), Self.maxBiasRadS)
                        biasZRadS = min(max(nextZ, -Self.maxBiasRadS), Self.maxBiasRadS)
                    }
                } else {
                    stationarySinceMs = timestampMs
                }
            } else {
                stationarySinceMs = nil
            }
            return cumulativeDriftRad
        }
    }

    /// Detects sustained smooth vertical acceleration pulses from elevator start/stop
    /// (`|filtered| in [0.30, 2.50] m/s²` sustained for `>= 400 ms` with no walking steps
    /// in the last `1 000 ms`, firing once per pulse with a `1 500 ms` cooldown).
    struct ElevatorImpulseDetector {
        static let filterTauMs: Double = 250.0
        static let minAccelMps2: Double = 0.30
        static let maxAccelMps2: Double = 2.50
        static let minSustainedMs: Int64 = 400
        static let stepQuietWindowMs: Int64 = 1_000
        static let cooldownMs: Int64 = 1_500
        static let maxSampleGapMs: Int64 = 250
        static let pendingTtlMs: Int64 = 5_000

        static func consumePending(pendingMs: inout Int64?, nowMs: Int64, hasBatch: Bool) -> Bool {
            guard let impulseMs = pendingMs else { return false }
            if (nowMs - impulseMs) > Self.pendingTtlMs {
                pendingMs = nil
                return false
            }
            if hasBatch {
                pendingMs = nil
                return true
            }
            return false
        }

        private(set) var filteredMps2: Double = 0.0
        private var lastTimestampMs: Int64?
        private var sustainedSinceMs: Int64?
        private var sustainedSign: Int = 0
        private var lastStepMs: Int64?
        private var lastTriggerMs: Int64?

        mutating func reset() {
            filteredMps2 = 0.0
            lastTimestampMs = nil
            sustainedSinceMs = nil
            sustainedSign = 0
            lastStepMs = nil
            lastTriggerMs = nil
        }

        mutating func noteStep(atMs timestampMs: Int64) {
            if let prev = lastStepMs {
                lastStepMs = max(prev, timestampMs)
            } else {
                lastStepMs = timestampMs
            }
            sustainedSinceMs = nil
            sustainedSign = 0
        }

        mutating func update(timestampMs: Int64, verticalLinAccelMps2: Double) -> Bool {
            guard verticalLinAccelMps2.isFinite else {
                sustainedSinceMs = nil
                sustainedSign = 0
                return false
            }
            guard let prev = lastTimestampMs else {
                lastTimestampMs = timestampMs
                filteredMps2 = 0.0
                return false
            }
            let dtMs = timestampMs - prev
            guard dtMs > 0 else { return false }
            if dtMs > Self.maxSampleGapMs {
                lastTimestampMs = timestampMs
                filteredMps2 = 0.0
                sustainedSinceMs = nil
                sustainedSign = 0
                return false
            }
            lastTimestampMs = timestampMs

            let alpha = Double(dtMs) / (Self.filterTauMs + Double(dtMs))
            filteredMps2 += alpha * (verticalLinAccelMps2 - filteredMps2)

            let stepQuiet: Bool
            if let lastStep = lastStepMs {
                stepQuiet = (timestampMs - lastStep) >= Self.stepQuietWindowMs
            } else {
                stepQuiet = true
            }
            let inCooldown: Bool
            if let lastTrigger = lastTriggerMs {
                inCooldown = (timestampMs - lastTrigger) < Self.cooldownMs
            } else {
                inCooldown = false
            }

            let mag = abs(filteredMps2)
            let sign = filteredMps2 >= 0.0 ? 1 : -1
            if stepQuiet && !inCooldown && mag >= Self.minAccelMps2 && mag <= Self.maxAccelMps2 {
                if sustainedSign == sign {
                    if let since = sustainedSinceMs {
                        if (timestampMs - since) >= Self.minSustainedMs {
                            lastTriggerMs = timestampMs
                            sustainedSinceMs = nil
                            sustainedSign = 0
                            return true
                        }
                    } else {
                        sustainedSinceMs = timestampMs
                    }
                } else {
                    sustainedSign = sign
                    sustainedSinceMs = timestampMs
                }
            } else {
                sustainedSinceMs = nil
                sustainedSign = 0
            }
            return false
        }
    }

    static let maxImuChunksPerFlush = 64

    private let pedometer = CMPedometer()
    private let motionManager = CMMotionManager()
    private let motionQueue: OperationQueue = {
        let q = OperationQueue()
        q.name = "dev.kanizu.nav.motion"
        q.maxConcurrentOperationCount = 1
        q.qualityOfService = .userInteractive
        return q
    }()
    private let motionLock = NSLock()
    private var latestMotionSnapshot: MotionSnapshot?
    private var motionRing = MotionRingBuffer()
    private var zaruTracker = ZaruBiasTracker()
    private var elevatorImpulseDetector = ElevatorImpulseDetector()
    private var pendingElevatorImpulseMs: Int64?
    private var pendingImuChunks: [[Double]] = []
    private var lastImuTimestampS: TimeInterval?
    private var recordImuChunks = false
    private let altimeter: CMAltimeter? = CMAltimeter.isRelativeAltitudeAvailable() ? CMAltimeter() : nil
    private let locationManager = CLLocationManager()

    private var flushTimer: Timer?
    private var pendingSteps: [[String: Any]] = []
    private var pendingBaro: [[String: Any]] = []
    private var pendingRadio: [[String: Any]] = []
    private var lastStepCount = 0
    private var lastDistanceM: Double?
    private var lastGravity: (x: Double, y: Double, z: Double)?
    private var latestHeading: CLHeading?
    private var latestBaroKpa: Double?
    private var latestRelAltitudeM: Double?
    private weak var traceSink: FieldTraceRawSink?
    private var lastPedometerEndMs: Int64?
    private var maxEmittedTimestampMs: Int64 = 0
    private let flushIntervalS: TimeInterval = 0.25

    override init() {
        super.init()
        locationManager.delegate = self
        locationManager.desiredAccuracy = kCLLocationAccuracyBest
    }

    func start() {
        guard !isActive else { return }
        isActive = true
        lastStepCount = 0
        lastDistanceM = nil
        lastGravity = nil
        latestHeading = nil
        latestBaroKpa = nil
        latestRelAltitudeM = nil
        lastPedometerEndMs = nil
        maxEmittedTimestampMs = 0
        motionLock.lock()
        latestMotionSnapshot = nil
        motionRing.removeAll()
        zaruTracker.reset()
        elevatorImpulseDetector.reset()
        pendingElevatorImpulseMs = nil
        pendingImuChunks.removeAll(keepingCapacity: true)
        lastImuTimestampS = nil
        recordImuChunks = (traceSink != nil)
        motionLock.unlock()

        if motionManager.isDeviceMotionAvailable {
            motionManager.deviceMotionUpdateInterval = 1.0 / 50.0
        }
        startPedometer()
        startDeviceMotion()
        startAltimeter()
        startLocationAndHeading()

        flushTimer = Timer.scheduledTimer(withTimeInterval: flushIntervalS, repeats: true) { [weak self] _ in
            self?.flush()
        }
    }

    func stop() {
        guard isActive else { return }
        isActive = false
        flushTimer?.invalidate()
        flushTimer = nil
        pedometer.stopUpdates()
        motionManager.stopDeviceMotionUpdates()
        motionQueue.cancelAllOperations()
        altimeter?.stopRelativeAltitudeUpdates()
        locationManager.stopUpdatingLocation()
        locationManager.stopUpdatingHeading()
        pendingSteps.removeAll()
        pendingBaro.removeAll()
        pendingRadio.removeAll()
        motionLock.lock()
        latestMotionSnapshot = nil
        motionRing.removeAll()
        zaruTracker.reset()
        elevatorImpulseDetector.reset()
        pendingElevatorImpulseMs = nil
        pendingImuChunks.removeAll()
        lastImuTimestampS = nil
        recordImuChunks = false
        motionLock.unlock()
        lastStepCount = 0
        lastDistanceM = nil
        lastGravity = nil
        latestHeading = nil
        latestBaroKpa = nil
        latestRelAltitudeM = nil
        lastPedometerEndMs = nil
        maxEmittedTimestampMs = 0
    }

    func setTraceSink(_ sink: FieldTraceRawSink?) {
        traceSink = sink
        motionLock.lock()
        recordImuChunks = (sink != nil)
        if sink == nil {
            pendingImuChunks.removeAll()
            lastImuTimestampS = nil
        }
        motionLock.unlock()
    }

    // MARK: - Pure sensor physics helpers (unit-tested)

    /// Gravity-projected upward kinematic acceleration in g's (`+(userAccel · gravity_unit)`).
    ///
    /// CoreMotion's raw accelerometer measures `-f = -(a_kin - g)` (flat face-up reads `z = -1`)
    /// and `gravity` points downward (`z = -1` face-up), so `userAcceleration = raw - gravity = -a_kin`.
    /// Lifting the phone face-up gives `userAcceleration.z < 0`, so `+(userAccel · gravity_unit)`
    /// yields upward-positive acceleration matching Android's `lin_az_g`.
    static func verticalLinearAccelG(
        userAccel: (x: Double, y: Double, z: Double),
        gravity: (x: Double, y: Double, z: Double)
    ) -> Double {
        let mag = sqrt(gravity.x * gravity.x + gravity.y * gravity.y + gravity.z * gravity.z)
        guard mag.isFinite, mag > 1e-6 else { return 0.0 }
        let dot = (userAccel.x * gravity.x + userAccel.y * gravity.y + userAccel.z * gravity.z) / mag
        return dot.isFinite ? dot : 0.0
    }

    /// Converts CoreMotion `CMAttitude.yaw` (CCW radians around +Z) to clockwise degrees in `[0, 360)`.
    static func clockwiseYawDeg(fromAttitudeYawRad yawRad: Double) -> Double {
        guard yawRad.isFinite else { return 0.0 }
        let deg = (-yawRad * 180.0 / .pi).truncatingRemainder(dividingBy: 360.0)
        return deg < 0 ? deg + 360.0 : deg
    }

    /// True when the 3D angular shift between two gravity vectors exceeds 40° (0.7 rad).
    static func didPoseChange(
        prev: (x: Double, y: Double, z: Double),
        curr: (x: Double, y: Double, z: Double),
        thresholdRad: Double = 0.7
    ) -> Bool {
        let magPrev = sqrt(prev.x * prev.x + prev.y * prev.y + prev.z * prev.z)
        let magCurr = sqrt(curr.x * curr.x + curr.y * curr.y + curr.z * curr.z)
        guard magPrev > 1e-6, magCurr > 1e-6 else { return false }
        let dot = (prev.x * curr.x + prev.y * curr.y + prev.z * curr.z) / (magPrev * magCurr)
        let clamped = min(max(dot, -1.0), 1.0)
        return acos(clamped) > thresholdRad
    }

    /// Converts a boot-uptime timestamp (`CMAltitudeData.timestamp`) into Unix epoch milliseconds.
    static func bootTimeToEpochMs(
        _ bootTimeS: TimeInterval,
        nowEpochS: TimeInterval = Date().timeIntervalSince1970,
        systemUptimeS: TimeInterval = ProcessInfo.processInfo.systemUptime
    ) -> Int64 {
        Int64((nowEpochS - systemUptimeS + bootTimeS) * 1000.0)
    }

    /// Computes step count delta and clamped per-step stride length from cumulative `CMPedometerData`.
    static func pedometerStepDelta(
        cumulativeSteps: Int,
        lastCumulativeSteps: Int,
        cumulativeDistanceM: Double?,
        lastCumulativeDistanceM: Double?
    ) -> (deltaSteps: Int, stepLengthM: Double) {
        let deltaSteps = max(0, cumulativeSteps - lastCumulativeSteps)
        guard deltaSteps > 0 else { return (0, 0.7) }
        if let dist = cumulativeDistanceM, let prevDist = lastCumulativeDistanceM {
            let deltaDist = dist - prevDist
            if deltaDist > 0 {
                let raw = deltaDist / Double(deltaSteps)
                return (deltaSteps, min(max(raw, 0.35), 1.2))
            }
        }
        return (deltaSteps, 0.7)
    }

    /// Distributes `deltaSteps` evenly across `(intervalStart ... endMs]`, preserving realistic
    /// multi-second `CMPedometer` batch cadence while staying strictly within
    /// `PositionEngine::admit_step`'s 3 500 ms step reorder tolerance.
    static func distributeStepTimestamps(
        deltaSteps: Int,
        endMs: Int64,
        lastPedometerEndMs: Int64?,
        maxEmittedTimestampMs: Int64
    ) -> [Int64] {
        guard deltaSteps > 0 else { return [] }
        let raw = max(
            lastPedometerEndMs ?? (endMs - Int64(deltaSteps) * 500),
            maxEmittedTimestampMs - 3_400,
            endMs - 3_500
        )
        let intervalStart = min(raw, endMs - 1)
        let span = endMs - intervalStart
        var timestamps: [Int64] = []
        timestamps.reserveCapacity(deltaSteps)
        for i in 0..<deltaSteps {
            let t = intervalStart + (span * Int64(i + 1)) / Int64(deltaSteps)
            timestamps.append(t)
        }
        return timestamps
    }

    /// Looks up the nearest historical motion sample within `±maxDeltaMs` (default 500 ms),
    /// falling back to `fallback` when no ring entry falls within the window.
    static func lookupMotionSample(
        atMs targetMs: Int64,
        in ring: MotionRingBuffer,
        fallback: MotionRingSample? = nil,
        maxDeltaMs: Int64 = 500
    ) -> MotionRingSample? {
        ring.nearestSample(atMs: targetMs, maxDeltaMs: maxDeltaMs) ?? fallback
    }

    /// Resolves historical `(yawRelDeg, poseChanged)` per step timestamp from the 4-second motion
    /// ring buffer, updating gravity step-by-step so mid-batch turns and pose flips land on the
    /// exact step where they occurred.
    static func resolvePerStepMotion(
        stepTimestamps: [Int64],
        ring: MotionRingBuffer,
        fallback: MotionRingSample?,
        initialGravity: (x: Double, y: Double, z: Double)?
    ) -> (entries: [(yawRelDeg: Double?, poseChanged: Bool)], finalGravity: (x: Double, y: Double, z: Double)?) {
        var entries: [(yawRelDeg: Double?, poseChanged: Bool)] = []
        entries.reserveCapacity(stepTimestamps.count)
        var prevGravity = initialGravity
        for stepTs in stepTimestamps {
            if let sample = lookupMotionSample(atMs: stepTs, in: ring, fallback: fallback) {
                let poseChanged: Bool
                if let prev = prevGravity {
                    poseChanged = didPoseChange(prev: prev, curr: sample.gravity)
                } else {
                    poseChanged = false
                }
                prevGravity = sample.gravity
                entries.append((yawRelDeg: sample.yawRelDeg, poseChanged: poseChanged))
            } else {
                entries.append((yawRelDeg: nil, poseChanged: false))
            }
        }
        return (entries, prevGravity)
    }

    /// Computes total magnetic field magnitude `|B|` (µT) only when CoreMotion reports a calibrated
    /// field (`accuracy != .uncalibrated`), preventing raw uncalibrated hard-iron offsets from
    /// tripping `MAG-VETO`.
    static func calibratedMagneticFieldMagnitudeUt(
        accuracy: CMMagneticFieldCalibrationAccuracy,
        x: Double,
        y: Double,
        z: Double
    ) -> Double? {
        guard accuracy != .uncalibrated else { return nil }
        return magneticFieldMagnitudeUt(x: x, y: y, z: z)
    }

    /// Resolves compass heading from `CLHeading` values; falls back to 180° uncertainty when unavailable.
    static func compassHeading(
        trueHeading: Double,
        magneticHeading: Double,
        headingAccuracy: Double
    ) -> (headingDeg: Double, accuracyDeg: Double, isTrue: Bool) {
        guard headingAccuracy.isFinite, headingAccuracy >= 0 else {
            return (0.0, 180.0, false)
        }
        let acc = min(max(headingAccuracy, 5.0), 180.0)
        if trueHeading.isFinite && trueHeading >= 0 {
            return (trueHeading, acc, true)
        }
        if magneticHeading.isFinite && magneticHeading >= 0 {
            return (magneticHeading, acc, false)
        }
        return (0.0, 180.0, false)
    }

    /// Computes total magnetic field magnitude `|B|` in microteslas (µT) from calibrated 3-axis vector.
    static func magneticFieldMagnitudeUt(x: Double, y: Double, z: Double) -> Double? {
        guard x.isFinite, y.isFinite, z.isFinite else { return nil }
        let mag = sqrt(x * x + y * y + z * z)
        guard mag.isFinite, mag > 1e-6 else { return nil }
        return mag
    }

    /// Validates `CLLocation.course` + `courseAccuracy` (`>= 0` and `<= 45°`), normalising into `[0, 360)`.
    static func validCourseDeg(course: Double, courseAccuracy: Double) -> Double? {
        guard course.isFinite, course >= 0, courseAccuracy.isFinite, courseAccuracy >= 0, courseAccuracy <= 45.0 else {
            return nil
        }
        let deg = course.truncatingRemainder(dividingBy: 360.0)
        return deg < 0 ? deg + 360.0 : deg
    }

    /// Builds a `position.sensors` radio entry, classifying `CLLocation.floor != nil` as `"apple_indoor"`
    /// with `floor_level` and forwarding valid `course` as `heading_deg`.
    static func radioEntry(
        timestampMs: Int64,
        lon: Double,
        lat: Double,
        horizontalAccuracy: Double,
        floorLevel: Int?,
        course: Double,
        courseAccuracy: Double
    ) -> [String: Any]? {
        guard horizontalAccuracy.isFinite, horizontalAccuracy > 0, horizontalAccuracy <= 30,
              lon.isFinite, lat.isFinite else {
            return nil
        }
        var entry: [String: Any] = [
            "timestamp_ms": timestampMs,
            "lon": lon,
            "lat": lat,
            "accuracy_m": horizontalAccuracy,
            "source": floorLevel != nil ? "apple_indoor" : "gnss_outdoor",
        ]
        if let floorLevel = floorLevel {
            entry["floor_level"] = floorLevel
        }
        if let headingDeg = validCourseDeg(course: course, courseAccuracy: courseAccuracy) {
            entry["heading_deg"] = headingDeg
        }
        return entry
    }

    // MARK: - Pedometer

    private func startPedometer() {
        guard CMPedometer.isStepCountingAvailable() else { return }
        pedometer.startUpdates(from: Date()) { [weak self] data, _ in
            guard let data else { return }
            let endMs = Int64(data.endDate.timeIntervalSince1970 * 1000.0)
            let cumulativeSteps = data.numberOfSteps.intValue
            let cumulativeDistance = data.distance?.doubleValue

            DispatchQueue.main.async { [weak self] in
                guard let self, self.isActive else { return }
                let (deltaSteps, stepLengthM) = Self.pedometerStepDelta(
                    cumulativeSteps: cumulativeSteps,
                    lastCumulativeSteps: self.lastStepCount,
                    cumulativeDistanceM: cumulativeDistance,
                    lastCumulativeDistanceM: self.lastDistanceM
                )
                self.lastStepCount = max(self.lastStepCount, cumulativeSteps)
                if let dist = cumulativeDistance {
                    self.lastDistanceM = dist
                }
                guard deltaSteps > 0 else { return }

                let compass: (headingDeg: Double, accuracyDeg: Double, isTrue: Bool)
                if let h = self.latestHeading {
                    compass = Self.compassHeading(
                        trueHeading: h.trueHeading,
                        magneticHeading: h.magneticHeading,
                        headingAccuracy: h.headingAccuracy
                    )
                } else {
                    compass = (0.0, 180.0, false)
                }

                let stepTimestamps = Self.distributeStepTimestamps(
                    deltaSteps: deltaSteps,
                    endMs: endMs,
                    lastPedometerEndMs: self.lastPedometerEndMs,
                    maxEmittedTimestampMs: self.maxEmittedTimestampMs
                )
                self.lastPedometerEndMs = endMs
                if let last = stepTimestamps.last {
                    self.maxEmittedTimestampMs = max(self.maxEmittedTimestampMs, last)
                }

                var magFieldUt: Double?
                self.motionLock.lock()
                if let lastTs = stepTimestamps.last {
                    self.zaruTracker.noteStep(atMs: lastTs)
                    self.elevatorImpulseDetector.noteStep(atMs: lastTs)
                }
                let fallbackSample: MotionRingSample?
                if let snap = self.latestMotionSnapshot {
                    fallbackSample = MotionRingSample(
                        timestampMs: snap.timestampMs,
                        yawRelDeg: snap.yawRelDeg,
                        gravity: snap.gravity
                    )
                    magFieldUt = snap.calibratedMagFieldUt
                } else if let dm = self.motionManager.deviceMotion {
                    let drift = self.zaruTracker.cumulativeDriftRad
                    fallbackSample = MotionRingSample(
                        timestampMs: Self.bootTimeToEpochMs(dm.timestamp),
                        yawRelDeg: Self.clockwiseYawDeg(fromAttitudeYawRad: dm.attitude.yaw - drift),
                        gravity: (x: dm.gravity.x, y: dm.gravity.y, z: dm.gravity.z)
                    )
                    magFieldUt = Self.calibratedMagneticFieldMagnitudeUt(
                        accuracy: dm.magneticField.accuracy,
                        x: dm.magneticField.field.x,
                        y: dm.magneticField.field.y,
                        z: dm.magneticField.field.z
                    )
                } else {
                    fallbackSample = nil
                }
                let resolved = Self.resolvePerStepMotion(
                    stepTimestamps: stepTimestamps,
                    ring: self.motionRing,
                    fallback: fallbackSample,
                    initialGravity: self.lastGravity
                )
                self.motionLock.unlock()

                let perStepEntries = resolved.entries
                self.lastGravity = resolved.finalGravity

                for (i, stepTs) in stepTimestamps.enumerated() {
                    let motion = perStepEntries[i]
                    var step: [String: Any] = [
                        "timestamp_ms": stepTs,
                        "step_length_m": stepLengthM,
                        "heading_deg": compass.headingDeg,
                        "heading_accuracy_deg": compass.accuracyDeg,
                        "heading_true": compass.isTrue,
                        "pose_changed": motion.poseChanged,
                    ]
                    if let yawRelDeg = motion.yawRelDeg {
                        step["yaw_rel_deg"] = yawRelDeg
                    }
                    if let magFieldUt = magFieldUt {
                        step["mag_field_ut"] = magFieldUt
                    }
                    self.pendingSteps.append(step)
                }
            }
        }
    }

    // MARK: - Device Motion

    private func startDeviceMotion() {
        guard motionManager.isDeviceMotionAvailable else { return }
        // Magnetometer-free attitude reference frame for steel-immune gyro yaw,
        // delivered on a dedicated serial queue so 50 Hz IMU chunk capture never blocks main.
        motionManager.startDeviceMotionUpdates(using: .xArbitraryZVertical, to: motionQueue) { [weak self] dm, _ in
            guard let self, let dm else { return }
            self.handleDeviceMotion(dm)
        }
    }

    private func handleDeviceMotion(_ dm: CMDeviceMotion) {
        let gx = dm.gravity.x
        let gy = dm.gravity.y
        let gz = dm.gravity.z
        let ax = gx + dm.userAcceleration.x
        let ay = gy + dm.userAcceleration.y
        let az = gz + dm.userAcceleration.z
        let rx = dm.rotationRate.x
        let ry = dm.rotationRate.y
        let rz = dm.rotationRate.z
        let calibratedMagUt = Self.calibratedMagneticFieldMagnitudeUt(
            accuracy: dm.magneticField.accuracy,
            x: dm.magneticField.field.x,
            y: dm.magneticField.field.y,
            z: dm.magneticField.field.z
        )
        let linAz = Self.verticalLinearAccelG(
            userAccel: (x: dm.userAcceleration.x, y: dm.userAcceleration.y, z: dm.userAcceleration.z),
            gravity: (x: gx, y: gy, z: gz)
        )
        let ts = dm.timestamp
        let epochMs = Self.bootTimeToEpochMs(ts)

        motionLock.lock()
        if elevatorImpulseDetector.update(timestampMs: epochMs, verticalLinAccelMps2: linAz * 9.80665) {
            pendingElevatorImpulseMs = epochMs
        }
        let driftRad = zaruTracker.update(
            timestampMs: epochMs,
            gx: rx,
            gy: ry,
            gz: rz,
            gravity: (x: gx, y: gy, z: gz)
        )
        let yawRelDeg = Self.clockwiseYawDeg(fromAttitudeYawRad: dm.attitude.yaw - driftRad)
        let snap = MotionSnapshot(
            timestampMs: epochMs,
            yawRelDeg: yawRelDeg,
            gravity: (x: gx, y: gy, z: gz),
            accelG: [ax, ay, az],
            gyroRadS: [rx, ry, rz],
            magAccuracy: Int(dm.magneticField.accuracy.rawValue),
            calibratedMagFieldUt: calibratedMagUt
        )
        latestMotionSnapshot = snap
        motionRing.append(
            MotionRingSample(
                timestampMs: epochMs,
                yawRelDeg: yawRelDeg,
                gravity: (x: gx, y: gy, z: gz)
            )
        )
        if recordImuChunks && pendingImuChunks.count < Self.maxImuChunksPerFlush {
            let dtMs: Double
            if let prev = lastImuTimestampS {
                dtMs = max(0.0, (ts - prev) * 1000.0)
            } else {
                dtMs = 0.0
            }
            lastImuTimestampS = ts
            pendingImuChunks.append([dtMs, ax, ay, az, rx, ry, rz, linAz])
        }
        motionLock.unlock()
    }

    // MARK: - Altimeter

    private func startAltimeter() {
        altimeter?.startRelativeAltitudeUpdates(to: .main) { [weak self] data, _ in
            guard let self, self.isActive, let data else { return }
            let ts = Self.bootTimeToEpochMs(data.timestamp)
            let kpa = data.pressure.doubleValue
            if kpa.isFinite {
                self.latestBaroKpa = kpa
            }
            let relAlt = data.relativeAltitude.doubleValue
            if relAlt.isFinite {
                self.latestRelAltitudeM = relAlt
            }
            let entry: [String: Any] = [
                "timestamp_ms": ts,
                "pressure_hpa": kpa * 10.0,
            ]
            self.pendingBaro.append(entry)
            self.maxEmittedTimestampMs = max(self.maxEmittedTimestampMs, ts)
        }
    }

    var locationStatus: SensorLocationStatus {
        Self.locationStatus(
            authorization: locationManager.authorizationStatus,
            accuracy: locationManager.accuracyAuthorization
        )
    }

    func requestPermissionsIfNeeded() {
        let current = locationStatus
        if current == .notDetermined {
            locationManager.requestWhenInUseAuthorization()
        } else {
            delegate?.sensorCollector(self, didUpdateLocationStatus: current)
        }
    }

    static func locationStatus(
        authorization: CLAuthorizationStatus,
        accuracy: CLAccuracyAuthorization
    ) -> SensorLocationStatus {
        switch authorization {
        case .denied, .restricted:
            return .denied
        case .authorizedWhenInUse, .authorizedAlways:
            return accuracy == .reducedAccuracy ? .authorizedReducedAccuracy : .authorizedFull
        case .notDetermined:
            return .notDetermined
        @unknown default:
            return .notDetermined
        }
    }

    // MARK: - Location & Heading

    private func startLocationAndHeading() {
        if CLLocationManager.headingAvailable() {
            locationManager.startUpdatingHeading()
        }
        let status = locationManager.authorizationStatus
        switch status {
        case .authorizedWhenInUse, .authorizedAlways:
            locationManager.startUpdatingLocation()
        case .notDetermined:
            locationManager.requestWhenInUseAuthorization()
        default:
            break
        }
        delegate?.sensorCollector(self, didUpdateLocationStatus: locationStatus)
    }

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        let mapped = Self.locationStatus(
            authorization: manager.authorizationStatus,
            accuracy: manager.accuracyAuthorization
        )
        delegate?.sensorCollector(self, didUpdateLocationStatus: mapped)
        guard isActive else { return }
        let status = manager.authorizationStatus
        if status == .authorizedWhenInUse || status == .authorizedAlways {
            manager.startUpdatingLocation()
        } else {
            manager.stopUpdatingLocation()
        }
    }

    func locationManager(_ manager: CLLocationManager, didUpdateHeading newHeading: CLHeading) {
        guard isActive else { return }
        latestHeading = newHeading
    }

    func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        guard isActive else { return }
        if let sink = traceSink {
            let authStr = manager.accuracyAuthorization == .reducedAccuracy ? "reduced" : "full"
            for location in locations where location.horizontalAccuracy >= 0 {
                sink.onRawLocation(
                    RawLocationSample(
                        lat: location.coordinate.latitude,
                        lon: location.coordinate.longitude,
                        horizontalAccuracyM: location.horizontalAccuracy,
                        altitudeM: location.verticalAccuracy >= 0 ? location.altitude : nil,
                        verticalAccuracyM: location.verticalAccuracy >= 0 ? location.verticalAccuracy : nil,
                        speedMps: location.speed >= 0 ? location.speed : nil,
                        courseDeg: location.course >= 0 ? location.course : nil,
                        floorLevel: location.floor?.level,
                        accuracyAuthorization: authStr
                    )
                )
            }
        }
        for location in locations {
            let ts = Int64(location.timestamp.timeIntervalSince1970 * 1000.0)
            guard let entry = Self.radioEntry(
                timestampMs: ts,
                lon: location.coordinate.longitude,
                lat: location.coordinate.latitude,
                horizontalAccuracy: location.horizontalAccuracy,
                floorLevel: location.floor?.level,
                course: location.course,
                courseAccuracy: location.courseAccuracy
            ) else { continue }
            pendingRadio.append(entry)
            maxEmittedTimestampMs = max(maxEmittedTimestampMs, ts)
        }
    }

    // MARK: - Flush

    private func flush() {
        guard isActive else { return }
        let steps = pendingSteps
        let baro = pendingBaro
        let radio = pendingRadio
        let freshBaroKpa = latestBaroKpa
        let freshRelAltitudeM = latestRelAltitudeM
        pendingSteps.removeAll(keepingCapacity: true)
        pendingBaro.removeAll(keepingCapacity: true)
        pendingRadio.removeAll(keepingCapacity: true)
        latestBaroKpa = nil
        latestRelAltitudeM = nil

        let hasBatch = !steps.isEmpty || !baro.isEmpty || !radio.isEmpty
        let wallNowMs = Int64(Date().timeIntervalSince1970 * 1000.0)

        motionLock.lock()
        let motionSnap = latestMotionSnapshot
        let zaruDriftRad = zaruTracker.cumulativeDriftRad
        let imuChunks = pendingImuChunks
        pendingImuChunks.removeAll(keepingCapacity: true)
        let nowMs = max(motionSnap?.timestampMs ?? wallNowMs, wallNowMs)
        let elevatorImpulse = ElevatorImpulseDetector.consumePending(
            pendingMs: &pendingElevatorImpulseMs,
            nowMs: nowMs,
            hasBatch: hasBatch
        )
        motionLock.unlock()

        if let sink = traceSink {
            var headingDeg: Double?
            var headingAccDeg: Double?
            var magFieldUt: Double?
            if let h = latestHeading {
                let compass = Self.compassHeading(
                    trueHeading: h.trueHeading,
                    magneticHeading: h.magneticHeading,
                    headingAccuracy: h.headingAccuracy
                )
                headingDeg = compass.headingDeg
                headingAccDeg = compass.accuracyDeg
                magFieldUt = Self.magneticFieldMagnitudeUt(x: h.x, y: h.y, z: h.z)
            }
            var yawRelDeg: Double?
            var gravityG: [Double]?
            var accelG: [Double]?
            var gyroRadS: [Double]?
            var magAccuracy: Int?
            if let motionSnap {
                yawRelDeg = motionSnap.yawRelDeg
                gravityG = [motionSnap.gravity.x, motionSnap.gravity.y, motionSnap.gravity.z]
                accelG = motionSnap.accelG
                gyroRadS = motionSnap.gyroRadS
                magAccuracy = motionSnap.magAccuracy
            } else if let dm = motionManager.deviceMotion {
                yawRelDeg = Self.clockwiseYawDeg(fromAttitudeYawRad: dm.attitude.yaw - zaruDriftRad)
                gravityG = [dm.gravity.x, dm.gravity.y, dm.gravity.z]
                accelG = [
                    dm.gravity.x + dm.userAcceleration.x,
                    dm.gravity.y + dm.userAcceleration.y,
                    dm.gravity.z + dm.userAcceleration.z,
                ]
                gyroRadS = [
                    dm.rotationRate.x,
                    dm.rotationRate.y,
                    dm.rotationRate.z,
                ]
                magAccuracy = Int(dm.magneticField.accuracy.rawValue)
            }
            sink.onRawSensors(
                RawSensorsSample(
                    headingDeg: headingDeg,
                    headingAccuracyDeg: headingAccDeg,
                    magFieldUt: magFieldUt,
                    magAccuracy: magAccuracy,
                    yawRelDeg: yawRelDeg,
                    gravityG: gravityG,
                    baroKpa: freshBaroKpa,
                    relAltitudeM: freshRelAltitudeM,
                    accelG: accelG,
                    gyroRadS: gyroRadS,
                    stepsBatch: steps.isEmpty ? nil : steps,
                    baroBatch: baro.isEmpty ? nil : baro,
                    radioBatch: radio.isEmpty ? nil : radio,
                    imuChunks: imuChunks.isEmpty ? nil : imuChunks
                )
            )
        }

        guard hasBatch else { return }

        var payload: [String: Any] = [:]
        if !steps.isEmpty { payload["steps"] = steps }
        if !baro.isEmpty { payload["baro"] = baro }
        if !radio.isEmpty { payload["radio"] = radio }
        if elevatorImpulse { payload["elevator_impulse"] = true }

        delegate?.sensorCollector(self, didFlush: payload)
    }
}
