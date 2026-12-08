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
        var yawRelDeg: Double
        var gravity: (x: Double, y: Double, z: Double)
        var accelG: [Double]
        var gyroRadS: [Double]
        var magAccuracy: Int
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

    /// Distributes `deltaSteps` evenly across `(intervalStart ... endMs]`, keeping timestamps
    /// strictly inside `PositionEngine::admit`'s 1 000 ms `reorder_tolerance_ms` window.
    static func distributeStepTimestamps(
        deltaSteps: Int,
        endMs: Int64,
        lastPedometerEndMs: Int64?,
        maxEmittedTimestampMs: Int64
    ) -> [Int64] {
        guard deltaSteps > 0 else { return [] }
        let raw = max(lastPedometerEndMs ?? (endMs - Int64(deltaSteps) * 500), maxEmittedTimestampMs - 900, endMs - 900)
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
                var magFieldUt: Double?
                if let h = self.latestHeading {
                    compass = Self.compassHeading(
                        trueHeading: h.trueHeading,
                        magneticHeading: h.magneticHeading,
                        headingAccuracy: h.headingAccuracy
                    )
                    magFieldUt = Self.magneticFieldMagnitudeUt(x: h.x, y: h.y, z: h.z)
                } else {
                    compass = (0.0, 180.0, false)
                }

                var yawRelDeg: Double?
                var poseChanged = false
                self.motionLock.lock()
                let motionSnap = self.latestMotionSnapshot
                self.motionLock.unlock()
                if let motionSnap {
                    yawRelDeg = motionSnap.yawRelDeg
                    let currGravity = motionSnap.gravity
                    if let prevGravity = self.lastGravity {
                        poseChanged = Self.didPoseChange(prev: prevGravity, curr: currGravity)
                    }
                    self.lastGravity = currGravity
                } else if let dm = self.motionManager.deviceMotion {
                    yawRelDeg = Self.clockwiseYawDeg(fromAttitudeYawRad: dm.attitude.yaw)
                    let currGravity = (x: dm.gravity.x, y: dm.gravity.y, z: dm.gravity.z)
                    if let prevGravity = self.lastGravity {
                        poseChanged = Self.didPoseChange(prev: prevGravity, curr: currGravity)
                    }
                    self.lastGravity = currGravity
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
                for (i, stepTs) in stepTimestamps.enumerated() {
                    var step: [String: Any] = [
                        "timestamp_ms": stepTs,
                        "step_length_m": stepLengthM,
                        "heading_deg": compass.headingDeg,
                        "heading_accuracy_deg": compass.accuracyDeg,
                        "heading_true": compass.isTrue,
                        "pose_changed": i == 0 && poseChanged,
                    ]
                    if let yawRelDeg = yawRelDeg {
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
        let yawRelDeg = Self.clockwiseYawDeg(fromAttitudeYawRad: dm.attitude.yaw)
        let gx = dm.gravity.x
        let gy = dm.gravity.y
        let gz = dm.gravity.z
        let ax = gx + dm.userAcceleration.x
        let ay = gy + dm.userAcceleration.y
        let az = gz + dm.userAcceleration.z
        let rx = dm.rotationRate.x
        let ry = dm.rotationRate.y
        let rz = dm.rotationRate.z
        let snap = MotionSnapshot(
            yawRelDeg: yawRelDeg,
            gravity: (x: gx, y: gy, z: gz),
            accelG: [ax, ay, az],
            gyroRadS: [rx, ry, rz],
            magAccuracy: Int(dm.magneticField.accuracy.rawValue)
        )
        let linAz = Self.verticalLinearAccelG(
            userAccel: (x: dm.userAcceleration.x, y: dm.userAcceleration.y, z: dm.userAcceleration.z),
            gravity: (x: gx, y: gy, z: gz)
        )
        let ts = dm.timestamp

        motionLock.lock()
        latestMotionSnapshot = snap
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

        motionLock.lock()
        let motionSnap = latestMotionSnapshot
        let imuChunks = pendingImuChunks
        pendingImuChunks.removeAll(keepingCapacity: true)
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
                yawRelDeg = Self.clockwiseYawDeg(fromAttitudeYawRad: dm.attitude.yaw)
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

        guard !steps.isEmpty || !baro.isEmpty || !radio.isEmpty else { return }

        var payload: [String: Any] = [:]
        if !steps.isEmpty { payload["steps"] = steps }
        if !baro.isEmpty { payload["baro"] = baro }
        if !radio.isEmpty { payload["radio"] = radio }

        delegate?.sensorCollector(self, didFlush: payload)
    }
}
