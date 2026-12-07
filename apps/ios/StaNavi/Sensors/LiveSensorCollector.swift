import CoreMotion
import CoreLocation
import Foundation

protocol SensorCollectorDelegate: AnyObject {
    func sensorCollector(_ collector: any SensorCollecting, didFlush payload: [String: Any])
}

protocol SensorCollecting: AnyObject {
    var delegate: SensorCollectorDelegate? { get set }
    var isActive: Bool { get }
    func start()
    func stop()
}

final class LiveSensorCollector: NSObject, SensorCollecting, CLLocationManagerDelegate {
    weak var delegate: SensorCollectorDelegate?
    private(set) var isActive = false

    private let pedometer = CMPedometer()
    private let motionManager = CMMotionManager()
    private let altimeter: CMAltimeter? = CMAltimeter.isRelativeAltitudeAvailable() ? CMAltimeter() : nil
    private let locationManager = CLLocationManager()

    private var flushTimer: Timer?
    private var pendingSteps: [[String: Any]] = []
    private var pendingBaro: [[String: Any]] = []
    private var pendingRadio: [[String: Any]] = []
    private var lastYawDeg: Double?
    private var lastGravityZ: Double?
    private let flushIntervalS: TimeInterval = 0.25

    override init() {
        super.init()
        locationManager.delegate = self
        locationManager.desiredAccuracy = kCLLocationAccuracyBest
    }

    func start() {
        guard !isActive else { return }
        isActive = true
        lastYawDeg = nil
        lastGravityZ = nil

        if CMMotionManager.isDeviceMotionAvailable {
            motionManager.deviceMotionUpdateInterval = 1.0 / 50.0
        }
        startPedometer()
        startDeviceMotion()
        startAltimeter()
        startLocationIfAuthorized()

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
        altimeter?.stopRelativeAltitudeUpdates()
        locationManager.stopUpdatingLocation()
        pendingSteps.removeAll()
        pendingBaro.removeAll()
        pendingRadio.removeAll()
    }

    // MARK: - Pedometer

    private func startPedometer() {
        guard CMPedometer.isStepCountingAvailable() else { return }
        pedometer.startUpdates(from: Date()) { [weak self] data, _ in
            guard let self, self.isActive, let data else { return }
            let ts = Int64(data.endDate.timeIntervalSince1970 * 1000)
            let heading = self.motionManager.deviceMotion?.heading ?? 0
            let headingAccuracy = self.motionManager.deviceMotion.map { max($0.magneticField.accuracy == .high ? 10.0 : 25.0, 10.0) } ?? 180.0

            var step: [String: Any] = [
                "timestamp_ms": ts,
                "step_length_m": 0.7,
                "heading_deg": heading,
                "heading_accuracy_deg": headingAccuracy,
            ]

            if let dm = self.motionManager.deviceMotion {
                let yaw = dm.attitude.yaw * 180.0 / .pi
                if let prev = self.lastYawDeg {
                    step["yaw_rel_deg"] = yaw - prev
                }
                self.lastYawDeg = yaw

                let gz = dm.gravity.z
                if let prevGz = self.lastGravityZ {
                    let angle = acos(min(max(gz * prevGz + dm.gravity.x * dm.gravity.x + dm.gravity.y * dm.gravity.y, -1), 1))
                    step["pose_changed"] = angle > 0.7
                }
                self.lastGravityZ = gz

                if dm.magneticField.accuracy != .uncalibrated {
                    step["heading_true"] = true
                }
            }

            DispatchQueue.main.async { [weak self] in
                self?.pendingSteps.append(step)
            }
        }
    }

    // MARK: - Device Motion

    private func startDeviceMotion() {
        guard motionManager.isDeviceMotionAvailable else { return }
        motionManager.startDeviceMotionUpdates(using: .xArbitraryZVertical)
    }

    // MARK: - Altimeter

    private func startAltimeter() {
        altimeter?.startRelativeAltitudeUpdates(to: .main) { [weak self] data, _ in
            guard let self, self.isActive, let data else { return }
            let ts = Int64(data.timestamp * 1000)
            let entry: [String: Any] = [
                "timestamp_ms": ts,
                "pressure_hpa": data.pressure.doubleValue * 10.0,
            ]
            self.pendingBaro.append(entry)
        }
    }

    // MARK: - Location

    private func startLocationIfAuthorized() {
        let status = locationManager.authorizationStatus
        if status == .authorizedWhenInUse || status == .authorizedAlways {
            locationManager.startUpdatingLocation()
        }
    }

    func locationManagerDidChangeAuthorization(_ manager: CLLocationManager) {
        guard isActive else { return }
        let status = manager.authorizationStatus
        if status == .authorizedWhenInUse || status == .authorizedAlways {
            manager.startUpdatingLocation()
        } else {
            manager.stopUpdatingLocation()
        }
    }

    func locationManager(_ manager: CLLocationManager, didUpdateLocations locations: [CLLocation]) {
        for location in locations {
            guard location.horizontalAccuracy > 0, location.horizontalAccuracy <= 30 else { continue }
            let ts = Int64(location.timestamp.timeIntervalSince1970 * 1000)
            let entry: [String: Any] = [
                "timestamp_ms": ts,
                "lon": location.coordinate.longitude,
                "lat": location.coordinate.latitude,
                "accuracy_m": location.horizontalAccuracy,
                "source": "gnss_outdoor",
            ]
            pendingRadio.append(entry)
        }
    }

    // MARK: - Flush

    private func flush() {
        guard isActive else { return }
        let steps = pendingSteps
        let baro = pendingBaro
        let radio = pendingRadio
        pendingSteps.removeAll(keepingCapacity: true)
        pendingBaro.removeAll(keepingCapacity: true)
        pendingRadio.removeAll(keepingCapacity: true)

        guard !steps.isEmpty || !baro.isEmpty || !radio.isEmpty else { return }

        var payload: [String: Any] = [:]
        if !steps.isEmpty { payload["steps"] = steps }
        if !baro.isEmpty { payload["baro"] = baro }
        if !radio.isEmpty { payload["radio"] = radio }

        delegate?.sensorCollector(self, didFlush: payload)
    }
}
