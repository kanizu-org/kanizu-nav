import Foundation

struct TripEvent: Codable {
    var kind: String
    var timestamp_ms: Int64
    var data: [String: Double]?
    var level_id: String?
}

protocol TripRecording: AnyObject {
    var isRecording: Bool { get }
    func start(stationId: String, packageGeneration: Int)
    func stop() -> URL?
    func recordSensors(_ payload: [String: Any])
    func recordPin(levelId: String, timestamp: Int64)
    func recordConfirmFloor(levelId: String, timestamp: Int64)
}

final class TripRecorder: TripRecording {
    private(set) var isRecording = false
    private var fileHandle: FileHandle?
    private var fileURL: URL?
    private var stationId: String?
    private var packageGeneration: Int?
    private let encoder = JSONEncoder()

    func start(stationId: String, packageGeneration: Int) {
        guard !isRecording else { return }
        self.stationId = stationId
        self.packageGeneration = packageGeneration

        let dir = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first!
            .appendingPathComponent("trips", isDirectory: true)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)

        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withFullDate, .withTime, .withDashSeparatorInDate]
        let name = "\(stationId)_\(formatter.string(from: Date())).knztrip"
        let url = dir.appendingPathComponent(name)
        FileManager.default.createFile(atPath: url.path, contents: nil)

        fileHandle = try? FileHandle(forWritingTo: url)
        fileURL = url
        isRecording = true

        let header: [String: Any] = [
            "schema": "knztrip-v1",
            "station_id": stationId,
            "package_generation": packageGeneration,
            "started_at": formatter.string(from: Date()),
        ]
        writeLine(header)
    }

    func stop() -> URL? {
        guard isRecording else { return nil }
        isRecording = false
        fileHandle?.closeFile()
        fileHandle = nil
        return fileURL
    }

    func recordSensors(_ payload: [String: Any]) {
        guard isRecording else { return }
        var line: [String: Any] = ["kind": "sensors"]
        if let steps = payload["steps"] as? [[String: Any]] {
            line["steps"] = steps.map(redactStep)
        }
        if let baro = payload["baro"] as? [[String: Any]] {
            line["baro"] = baro
        }
        writeLine(line)
    }

    func recordPin(levelId: String, timestamp: Int64) {
        guard isRecording else { return }
        writeLine(["kind": "pin", "timestamp_ms": timestamp, "level_id": levelId])
    }

    func recordConfirmFloor(levelId: String, timestamp: Int64) {
        guard isRecording else { return }
        writeLine(["kind": "confirm_floor", "timestamp_ms": timestamp, "level_id": levelId])
    }

    private func redactStep(_ step: [String: Any]) -> [String: Any] {
        var out: [String: Any] = [:]
        out["timestamp_ms"] = step["timestamp_ms"]
        out["step_length_m"] = step["step_length_m"]
        out["heading_deg"] = step["heading_deg"]
        if let yaw = step["yaw_rel_deg"] { out["yaw_rel_deg"] = yaw }
        if let pose = step["pose_changed"] { out["pose_changed"] = pose }
        return out
    }

    private func writeLine(_ dict: [String: Any]) {
        guard let data = try? JSONSerialization.data(withJSONObject: dict, options: [.sortedKeys]),
              let handle = fileHandle else { return }
        var line = data
        line.append(0x0A)
        handle.write(line)
    }
}
