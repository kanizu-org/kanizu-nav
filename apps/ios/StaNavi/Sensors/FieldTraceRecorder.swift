import Foundation
import os

/// Raw GNSS / CoreLocation fix emitted for field trace diagnostics.
struct RawLocationSample {
    var lat: Double
    var lon: Double
    var horizontalAccuracyM: Double
    var altitudeM: Double? = nil
    var verticalAccuracyM: Double? = nil
    var speedMps: Double? = nil
    var courseDeg: Double? = nil
    var floorLevel: Int? = nil
    var accuracyAuthorization: String? = nil
}

/// Raw sensor telemetry snapshot emitted on collector flush while field trace recording is active.
struct RawSensorsSample {
    var headingDeg: Double? = nil
    var headingAccuracyDeg: Double? = nil
    var magFieldUt: Double? = nil
    var magAccuracy: Int? = nil
    var yawRelDeg: Double? = nil
    var gravityG: [Double]? = nil
    var baroKpa: Double? = nil
    var relAltitudeM: Double? = nil
    var accelG: [Double]? = nil
    var gyroRadS: [Double]? = nil
    var stepsBatch: [[String: Any]]? = nil
    var baroBatch: [[String: Any]]? = nil
    var radioBatch: [[String: Any]]? = nil
    var imuChunks: [[Double]]? = nil
}

/// Lightweight thermal and memory telemetry snapshot for field trace diagnostics.
struct SystemTelemetrySnapshot: Equatable {
    var thermalTier: Int? = nil
    var lowPowerMode: Bool? = nil
    var availMemMb: Int? = nil
}

/// Periodic / throttled navigation & positioning engine snapshot for walk alignment.
struct EngineSnapshotSample {
    var phase: String
    var floorId: String? = nil
    var xM: Double? = nil
    var yM: Double? = nil
    var headingDeg: Double? = nil
    var confidence: Double? = nil
    var uncertaintyM: Double? = nil
    var stale: Bool = false
    var activeStepIdx: Int? = nil
    var remainingM: Double? = nil
    var routeProfile: String? = nil
    var tier: String? = nil
    var nodeId: Int? = nil
    var edgeId: Int? = nil
    var floorLocked: Bool? = nil
    var zoneAmbiguous: Bool? = nil
    var hypotheses: Int? = nil
    var verticalMode: String? = nil
    var baroQuarantined: Bool? = nil
    var pistonSpikeRejected: Bool? = nil
    var spikesRejectedTotal: Int? = nil
    var baroAltitudeM: Double? = nil
    var baroFilteredHpa: Double? = nil
    var radioVerdict: String? = nil
    var thermalTier: Int? = nil
    var lowPowerMode: Bool? = nil
    var availMemMb: Int? = nil
}

/// Optional raw-sample sink attached to `LiveSensorCollector` only while recording is active.
protocol FieldTraceRawSink: AnyObject {
    func onRawLocation(_ sample: RawLocationSample)
    func onRawSensors(_ sample: RawSensorsSample)
}

protocol FieldTraceRecording: FieldTraceRawSink {
    var isRecording: Bool { get }
    var startedMonotonicMs: Int64? { get }
    var markCount: Int { get }
    var lastFinishedPath: String? { get }

    @discardableResult
    func start(stationId: String, packageGeneration: Int, liveSensorsActive: Bool) -> Int64?
    @discardableResult
    func stop() -> URL?
    func recordLocation(_ sample: RawLocationSample)
    func recordSensors(_ sample: RawSensorsSample)
    func recordEngineSnapshot(_ sample: EngineSnapshotSample, force: Bool)
    func recordUserFix(kind: String, payload: [String: Any])
    @discardableResult
    func recordMark(
        label: String?,
        floorId: String?,
        xM: Double?,
        yM: Double?,
        gtLabel: String?,
        gtNodeId: Int?,
        gtFloorId: String?,
        gtXM: Double?,
        gtYM: Double?
    ) -> Int?
}

extension FieldTraceRecording {
    func onRawLocation(_ sample: RawLocationSample) {
        recordLocation(sample)
    }

    func onRawSensors(_ sample: RawSensorsSample) {
        recordSensors(sample)
    }
}

/// Pure tap-window tracker for the 5-tap App Version unlock of Field Diagnostics in Release builds.
final class VersionTapUnlocker {
    private let requiredTaps: Int
    private let windowMs: Int64
    private var taps: [Int64] = []

    init(requiredTaps: Int = 5, windowMs: Int64 = 3_000) {
        self.requiredTaps = requiredTaps
        self.windowMs = windowMs
    }

    /// Records a tap at `nowMs` and returns `true` when `requiredTaps` occur within `windowMs`.
    func registerTap(nowMs: Int64) -> Bool {
        taps.removeAll { nowMs - $0 > windowMs }
        taps.append(nowMs)
        if taps.count >= requiredTaps {
            taps.removeAll()
            return true
        }
        return false
    }

    func reset() {
        taps.removeAll()
    }
}

/// Opt-in, thread-safe line-delimited JSONL (`knz-field-trace-v2`) recorder for live field walks.
/// Writes directly to `cachesDirectory/traces/trace-<station>-<yyyyMMdd'T'HHmmss'Z'>.jsonl`
/// and flushes cleanly so phone screen recordings can be aligned to monotonic `elapsed_ms`.
final class FieldTraceRecorder: FieldTraceRecording {
    static let schema = "knz-field-trace-v2"
    static let tracesDirName = "traces"
    static let snapshotMinIntervalMs: Int64 = 250
    static let imuChunkWidth = 8
    static let maxImuChunksPerFlush = 64

    private let lock = NSLock()
    private let tracesDir: URL
    private let unixMs: () -> Int64
    private let monotonicMs: () -> Int64
    private let appVersion: String
    private let osVersion: String
    private let deviceModel: String
    private let telemetryProvider: () -> SystemTelemetrySnapshot?

    private var fileHandle: FileHandle?
    private var activeURL: URL?
    private var startMonoMs: Int64 = 0
    private var lastSnapshotMonoMs: Int64?
    private var eventCount: Int = 0
    private var _isRecording = false
    private var _startedMonotonicMs: Int64?
    private var _markCount = 0
    private var _lastFinishedPath: String?

    var isRecording: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _isRecording
    }

    var startedMonotonicMs: Int64? {
        lock.lock()
        defer { lock.unlock() }
        return _startedMonotonicMs
    }

    var markCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return _markCount
    }

    var lastFinishedPath: String? {
        lock.lock()
        defer { lock.unlock() }
        return _lastFinishedPath
    }

    init(
        tracesDir: URL? = nil,
        unixMs: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000.0) },
        monotonicMs: @escaping () -> Int64 = { Int64(ProcessInfo.processInfo.systemUptime * 1000.0) },
        appVersion: String = AboutContent.appVersionText(),
        osVersion: String = ProcessInfo.processInfo.operatingSystemVersionString,
        deviceModel: String = FieldTraceRecorder.defaultDeviceModel(),
        telemetryProvider: @escaping () -> SystemTelemetrySnapshot? = { FieldTraceRecorder.defaultSystemTelemetry() }
    ) {
        if let tracesDir {
            self.tracesDir = tracesDir
        } else {
            let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
                ?? FileManager.default.temporaryDirectory
            self.tracesDir = caches.appendingPathComponent(Self.tracesDirName, isDirectory: true)
        }
        self.unixMs = unixMs
        self.monotonicMs = monotonicMs
        self.appVersion = appVersion
        self.osVersion = osVersion
        self.deviceModel = deviceModel
        self.telemetryProvider = telemetryProvider
    }

    @discardableResult
    func start(stationId: String, packageGeneration: Int, liveSensorsActive: Bool) -> Int64? {
        lock.lock()
        defer { lock.unlock() }
        if _isRecording { return _startedMonotonicMs }

        do {
            try FileManager.default.createDirectory(at: tracesDir, withIntermediateDirectories: true)
        } catch {
            return nil
        }

        let startedUnix = unixMs()
        let startedMono = monotonicMs()
        let sanitized = Self.sanitizeStationId(stationId)
        let stamp = Self.utcFilenameStamp(unixMs: startedUnix)
        let url = tracesDir.appendingPathComponent("trace-\(sanitized)-\(stamp).jsonl")
        guard FileManager.default.createFile(atPath: url.path, contents: nil),
              let handle = try? FileHandle(forWritingTo: url) else {
            return nil
        }

        fileHandle = handle
        activeURL = url
        startMonoMs = startedMono
        lastSnapshotMonoMs = nil
        eventCount = 0
        _markCount = 0
        _startedMonotonicMs = startedMono
        _isRecording = true

        var header: [String: Any] = [
            "type": "header",
            "schema": Self.schema,
            "station_id": stationId,
            "package_generation": packageGeneration,
            "platform": "ios",
            "os_version": osVersion,
            "device_model": deviceModel,
            "app_version": appVersion,
            "live_sensors_active": liveSensorsActive,
            "imu_accel_convention": "coremotion_neg_proper",
            "imu_lin_az_sign": "up_positive",
            "started_unix_ms": startedUnix,
            "started_monotonic_ms": startedMono,
        ]
        if let telemetry = telemetryProvider() {
            Self.appendSystemTelemetry(
                to: &header,
                thermalTier: telemetry.thermalTier,
                lowPowerMode: telemetry.lowPowerMode,
                availMemMb: telemetry.availMemMb
            )
        }
        _ = writeLineLocked(header, sync: true)
        return startedMono
    }

    @discardableResult
    func stop() -> URL? {
        lock.lock()
        defer { lock.unlock() }
        guard _isRecording else { return nil }

        let monoNow = monotonicMs()
        let unixNow = unixMs()
        let elapsed = max(Int64(0), monoNow - startMonoMs)
        let footer: [String: Any] = [
            "type": "footer",
            "unix_ms": unixNow,
            "monotonic_ms": monoNow,
            "elapsed_ms": elapsed,
            "event_count": eventCount,
            "mark_count": _markCount,
        ]
        _ = writeLineLocked(footer, sync: true)

        _isRecording = false
        _startedMonotonicMs = nil
        lastSnapshotMonoMs = nil
        try? fileHandle?.close()
        fileHandle = nil
        let finished = activeURL
        activeURL = nil
        _lastFinishedPath = finished?.path
        return finished
    }

    func recordLocation(_ sample: RawLocationSample) {
        lock.lock()
        defer { lock.unlock() }
        guard _isRecording,
              sample.lat.isFinite,
              sample.lon.isFinite,
              sample.horizontalAccuracyM.isFinite else { return }

        let monoNow = monotonicMs()
        let unixNow = unixMs()
        let elapsed = max(Int64(0), monoNow - startMonoMs)
        var obj: [String: Any] = [
            "type": "raw_location",
            "unix_ms": unixNow,
            "monotonic_ms": monoNow,
            "elapsed_ms": elapsed,
            "lat": sample.lat,
            "lon": sample.lon,
            "horizontal_accuracy_m": sample.horizontalAccuracyM,
        ]
        if let alt = sample.altitudeM, alt.isFinite { obj["altitude_m"] = alt }
        if let vAcc = sample.verticalAccuracyM, vAcc.isFinite { obj["vertical_accuracy_m"] = vAcc }
        if let spd = sample.speedMps, spd.isFinite { obj["speed_mps"] = spd }
        if let course = sample.courseDeg, course.isFinite { obj["course_deg"] = course }
        if let floor = sample.floorLevel { obj["floor_level"] = floor }
        if let auth = sample.accuracyAuthorization, !auth.isEmpty { obj["accuracy_authorization"] = auth }

        if writeLineLocked(obj, sync: false) {
            eventCount += 1
        }
    }

    func recordSensors(_ sample: RawSensorsSample) {
        lock.lock()
        defer { lock.unlock() }
        guard _isRecording else { return }

        let validGravity = sample.gravityG.flatMap { $0.count == 3 && $0.allSatisfy(\.isFinite) ? $0 : nil }
        let validAccel = sample.accelG.flatMap { $0.count == 3 && $0.allSatisfy(\.isFinite) ? $0 : nil }
        let validGyro = sample.gyroRadS.flatMap { $0.count == 3 && $0.allSatisfy(\.isFinite) ? $0 : nil }
        let validSteps = sample.stepsBatch.flatMap { $0.isEmpty ? nil : $0 }
        let validBaro = sample.baroBatch.flatMap { $0.isEmpty ? nil : $0 }
        let validRadio = sample.radioBatch.flatMap { $0.isEmpty ? nil : $0 }
        let validImuChunks: [[Double]]? = sample.imuChunks.flatMap { chunks in
            let filtered = Array(
                chunks
                    .filter { $0.count == Self.imuChunkWidth && $0.allSatisfy(\.isFinite) }
                    .prefix(Self.maxImuChunksPerFlush)
            )
            return filtered.isEmpty ? nil : filtered
        }

        let hasAny = (sample.headingDeg?.isFinite == true)
            || (sample.headingAccuracyDeg?.isFinite == true)
            || (sample.magFieldUt?.isFinite == true)
            || (sample.magAccuracy != nil)
            || (sample.yawRelDeg?.isFinite == true)
            || (validGravity != nil)
            || (sample.baroKpa?.isFinite == true)
            || (sample.relAltitudeM?.isFinite == true)
            || (validAccel != nil)
            || (validGyro != nil)
            || (validSteps != nil)
            || (validBaro != nil)
            || (validRadio != nil)
            || (validImuChunks != nil)
        guard hasAny else { return }

        let monoNow = monotonicMs()
        let unixNow = unixMs()
        let elapsed = max(Int64(0), monoNow - startMonoMs)
        var obj: [String: Any] = [
            "type": "raw_sensors",
            "unix_ms": unixNow,
            "monotonic_ms": monoNow,
            "elapsed_ms": elapsed,
        ]
        if let h = sample.headingDeg, h.isFinite { obj["heading_deg"] = h }
        if let ha = sample.headingAccuracyDeg, ha.isFinite { obj["heading_accuracy_deg"] = ha }
        if let m = sample.magFieldUt, m.isFinite { obj["mag_field_ut"] = m }
        if let ma = sample.magAccuracy { obj["mag_accuracy"] = ma }
        if let y = sample.yawRelDeg, y.isFinite { obj["yaw_rel_deg"] = y }
        if let g = validGravity { obj["gravity_g"] = g }
        if let b = sample.baroKpa, b.isFinite { obj["baro_kpa"] = b }
        if let ra = sample.relAltitudeM, ra.isFinite { obj["rel_altitude_m"] = ra }
        if let accel = validAccel { obj["accel_g"] = accel }
        if let gyro = validGyro { obj["gyro_rad_s"] = gyro }
        if let steps = validSteps { obj["steps_batch"] = steps }
        if let baro = validBaro { obj["baro_batch"] = baro }
        if let radio = validRadio { obj["radio_batch"] = radio }
        if let chunks = validImuChunks { obj["imu_chunks"] = chunks }

        if writeLineLocked(obj, sync: false) {
            eventCount += 1
        }
    }

    func recordEngineSnapshot(_ sample: EngineSnapshotSample, force: Bool) {
        lock.lock()
        defer { lock.unlock() }
        guard _isRecording else { return }

        let monoNow = monotonicMs()
        if !force, let last = lastSnapshotMonoMs, (monoNow - last) < Self.snapshotMinIntervalMs {
            return
        }
        lastSnapshotMonoMs = monoNow
        let unixNow = unixMs()
        let elapsed = max(Int64(0), monoNow - startMonoMs)
        var obj: [String: Any] = [
            "type": "engine_snapshot",
            "unix_ms": unixNow,
            "monotonic_ms": monoNow,
            "elapsed_ms": elapsed,
            "phase": sample.phase,
            "stale": sample.stale,
        ]
        if let floorId = sample.floorId, !floorId.isEmpty { obj["floor_id"] = floorId }
        if let x = sample.xM, x.isFinite { obj["x_m"] = x }
        if let y = sample.yM, y.isFinite { obj["y_m"] = y }
        if let h = sample.headingDeg, h.isFinite { obj["heading_deg"] = h }
        if let c = sample.confidence, c.isFinite { obj["confidence"] = c }
        if let u = sample.uncertaintyM, u.isFinite { obj["uncertainty_m"] = u }
        if let idx = sample.activeStepIdx { obj["active_step_idx"] = idx }
        if let rem = sample.remainingM, rem.isFinite { obj["remaining_m"] = rem }
        if let prof = sample.routeProfile, !prof.isEmpty { obj["route_profile"] = prof }
        if let tier = sample.tier, !tier.isEmpty { obj["tier"] = tier }
        if let nodeId = sample.nodeId { obj["node_id"] = nodeId }
        if let edgeId = sample.edgeId { obj["edge_id"] = edgeId }
        if let floorLocked = sample.floorLocked { obj["floor_locked"] = floorLocked }
        if let zoneAmbiguous = sample.zoneAmbiguous { obj["zone_ambiguous"] = zoneAmbiguous }
        if let hypotheses = sample.hypotheses { obj["hypotheses"] = hypotheses }
        if let verticalMode = sample.verticalMode, !verticalMode.isEmpty { obj["vertical_mode"] = verticalMode }
        if let baroQuarantined = sample.baroQuarantined { obj["baro_quarantined"] = baroQuarantined }
        if let pistonSpikeRejected = sample.pistonSpikeRejected { obj["piston_spike_rejected"] = pistonSpikeRejected }
        if let spikesRejectedTotal = sample.spikesRejectedTotal { obj["spikes_rejected_total"] = spikesRejectedTotal }
        if let baroAltitudeM = sample.baroAltitudeM, baroAltitudeM.isFinite { obj["baro_altitude_m"] = baroAltitudeM }
        if let baroFilteredHpa = sample.baroFilteredHpa, baroFilteredHpa.isFinite { obj["baro_filtered_hpa"] = baroFilteredHpa }
        if let radioVerdict = sample.radioVerdict, !radioVerdict.isEmpty { obj["radio_verdict"] = radioVerdict }
        let needsTelemetry = sample.thermalTier == nil || sample.lowPowerMode == nil || sample.availMemMb == nil
        let telemetry = needsTelemetry ? telemetryProvider() : nil
        Self.appendSystemTelemetry(
            to: &obj,
            thermalTier: sample.thermalTier ?? telemetry?.thermalTier,
            lowPowerMode: sample.lowPowerMode ?? telemetry?.lowPowerMode,
            availMemMb: sample.availMemMb ?? telemetry?.availMemMb
        )

        if writeLineLocked(obj, sync: false) {
            eventCount += 1
        }
    }

    func recordUserFix(kind: String, payload: [String: Any]) {
        lock.lock()
        defer { lock.unlock() }
        guard _isRecording else { return }
        let trimmedKind = kind.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedKind.isEmpty else { return }

        let monoNow = monotonicMs()
        let unixNow = unixMs()
        let elapsed = max(Int64(0), monoNow - startMonoMs)
        let obj: [String: Any] = [
            "type": "user_fix",
            "unix_ms": unixNow,
            "monotonic_ms": monoNow,
            "elapsed_ms": elapsed,
            "kind": trimmedKind,
            "payload": payload,
        ]
        if writeLineLocked(obj, sync: true) {
            eventCount += 1
        }
    }

    @discardableResult
    func recordMark(
        label: String?,
        floorId: String?,
        xM: Double?,
        yM: Double?,
        gtLabel: String? = nil,
        gtNodeId: Int? = nil,
        gtFloorId: String? = nil,
        gtXM: Double? = nil,
        gtYM: Double? = nil
    ) -> Int? {
        lock.lock()
        defer { lock.unlock() }
        guard _isRecording else { return nil }

        let monoNow = monotonicMs()
        let unixNow = unixMs()
        let elapsed = max(Int64(0), monoNow - startMonoMs)
        let seq = _markCount + 1
        let trimmed = label?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedLabel = (trimmed?.isEmpty == false) ? trimmed! : "mark_\(seq)"
        var obj: [String: Any] = [
            "type": "mark",
            "unix_ms": unixNow,
            "monotonic_ms": monoNow,
            "elapsed_ms": elapsed,
            "seq": seq,
            "label": resolvedLabel,
        ]
        if let floorId, !floorId.isEmpty {
            obj["floor_id"] = floorId
            obj["est_floor_id"] = floorId
        }
        if let x = xM, x.isFinite {
            obj["x_m"] = x
            obj["est_x_m"] = x
        }
        if let y = yM, y.isFinite {
            obj["y_m"] = y
            obj["est_y_m"] = y
        }
        if let trimmedGt = gtLabel?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmedGt.isEmpty {
            obj["gt_label"] = trimmedGt
        }
        if let gtNodeId { obj["gt_node_id"] = gtNodeId }
        if let gtFloorId, !gtFloorId.isEmpty { obj["gt_floor_id"] = gtFloorId }
        if let gtX = gtXM, gtX.isFinite { obj["gt_x_m"] = gtX }
        if let gtY = gtYM, gtY.isFinite { obj["gt_y_m"] = gtY }

        guard writeLineLocked(obj, sync: true) else { return nil }
        _markCount = seq
        eventCount += 1
        return seq
    }

    private func writeLineLocked(_ dict: [String: Any], sync: Bool) -> Bool {
        guard let handle = fileHandle,
              JSONSerialization.isValidJSONObject(dict),
              var data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys]) else {
            return false
        }
        data.append(0x0A)
        do {
            try handle.write(contentsOf: data)
            if sync {
                try? handle.synchronize()
            }
            return true
        } catch {
            return false
        }
    }

    /// Sanitizes a station ID to `[A-Za-z0-9._-]` for safe filenames (fallback `"station"`).
    static func sanitizeStationId(_ raw: String) -> String {
        var out = ""
        out.reserveCapacity(raw.count)
        for scalar in raw.unicodeScalars {
            let v = scalar.value
            let isUpper = v >= 65 && v <= 90
            let isLower = v >= 97 && v <= 122
            let isDigit = v >= 48 && v <= 57
            let isPunct = v == 46 || v == 95 || v == 45 // '.', '_', '-'
            if isUpper || isLower || isDigit || isPunct {
                out.unicodeScalars.append(scalar)
            } else {
                out.append("_")
            }
        }
        let trimSet = CharacterSet(charactersIn: "._-")
        let trimmed = out.trimmingCharacters(in: trimSet)
        return trimmed.isEmpty ? "station" : trimmed
    }

    /// Formats monotonic elapsed milliseconds as `REC MM:SS.t` with tabular tenths.
    static func formatRecClock(_ elapsedMs: Int64) -> String {
        let clamped = max(Int64(0), elapsedMs)
        let minutes = clamped / 60_000
        let seconds = (clamped % 60_000) / 1_000
        let tenths = (clamped % 1_000) / 100
        return String(format: "REC %02lld:%02lld.%lld", minutes, seconds, tenths)
    }

    private static func utcFilenameStamp(unixMs: Int64) -> String {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.dateFormat = "yyyyMMdd'T'HHmmss'Z'"
        return formatter.string(from: Date(timeIntervalSince1970: Double(unixMs) / 1000.0))
    }

    private static func appendSystemTelemetry(
        to dict: inout [String: Any],
        thermalTier: Int?,
        lowPowerMode: Bool?,
        availMemMb: Int?
    ) {
        if let thermalTier { dict["thermal_tier"] = thermalTier }
        if let lowPowerMode { dict["low_power_mode"] = lowPowerMode }
        if let availMemMb, availMemMb >= 0 { dict["avail_mem_mb"] = availMemMb }
    }

    /// Advisory Jetsam headroom in MiB via iOS 13+ `os_proc_available_memory()`, or `nil` when 0.
    static func defaultAvailableMemoryMb() -> Int? {
        let bytes = os_proc_available_memory()
        guard bytes > 0 else { return nil }
        return Int(bytes / (1024 * 1024))
    }

    static func defaultSystemTelemetry() -> SystemTelemetrySnapshot {
        let info = ProcessInfo.processInfo
        return SystemTelemetrySnapshot(
            thermalTier: ThermalTier(processInfoState: info.thermalState).rawValue,
            lowPowerMode: info.isLowPowerModeEnabled,
            availMemMb: defaultAvailableMemoryMb()
        )
    }

    static func defaultDeviceModel() -> String {
        var systemInfo = utsname()
        uname(&systemInfo)
        let mirror = Mirror(reflecting: systemInfo.machine)
        let id = mirror.children.reduce(into: "") { acc, element in
            guard let value = element.value as? Int8, value != 0 else { return }
            acc.append(Character(UnicodeScalar(UInt8(bitPattern: value))))
        }
        return id.isEmpty ? "iOS" : id
    }
}
