import CryptoKit
import Darwin
import Foundation

/// Immutable content-addressed, SIGBUS-safe atomic sideload store for `.knznav` bundles
/// and per-station offline `overlay.json` files (ADR-02).
///
/// Guarantees:
/// - Never overwrites an mmap'd `.knznav` file in place (prevents `SIGBUS`).
/// - Stages incoming bundles to a unique `.tmp` file, calls `fsync`, validates the bundle
///   before activation, sets `completeUntilFirstUserAuthentication` file protection,
///   and atomically renames to immutable `<sha256>.knznav`.
/// - Tracks `active` + `previous` hashes in an atomically replaced `active.json` pointer
///   for 1-step automatic rollback if opening the newly activated bundle fails.
/// - Defers garbage collection (`gc`) until after the caller closes the previous map/session.
/// - Persists the last accepted offline `overlay.json` per `station_id` and restores it on reopen.
///   An offline update replaces it only when it is for the station and provably newer.
final class SideloadStore: @unchecked Sendable {
    struct Pointer: Codable, Equatable {
        let active: String
        let previous: String?
        let sourceStamp: String?
        let rejectedStamp: String?
        let updatedAtMs: Int64

        init(active: String, previous: String?, sourceStamp: String?, rejectedStamp: String? = nil, updatedAtMs: Int64) {
            self.active = active
            self.previous = previous
            self.sourceStamp = sourceStamp
            self.rejectedStamp = rejectedStamp
            self.updatedAtMs = updatedAtMs
        }
    }

    struct InstallResult: Equatable {
        let hash: String
        let url: URL
        let pointer: Pointer
        let reused: Bool
    }

    struct OpenResult<T> {
        let hash: String
        let url: URL
        let value: T
        let rolledBack: Bool
    }

    enum StoreError: Error, LocalizedError, Equatable {
        case notInstalled(String)
        case invalidBundle(String)
        case posix(Int32, String)

        var errorDescription: String? {
            switch self {
            case .notInstalled(let key): return "No installed bundle for \(key)"
            case .invalidBundle(let reason): return "Invalid bundle: \(reason)"
            case .posix(let code, let op): return "\(op) failed (errno \(code))"
            }
        }
    }

    static let dirName = "sideload"
    static let activePointerName = "active.json"
    static let staleTmpSeconds: TimeInterval = 60
    static let maxOverlayBytes: Int64 = 4 * 1024 * 1024

    let root: URL
    private let fileManager: FileManager

    init(root: URL, fileManager: FileManager = .default) {
        self.root = root
        self.fileManager = fileManager
    }

    /// Default app-private store under `Application Support/sideload`.
    static func defaultStore(fileManager: FileManager = .default) throws -> SideloadStore {
        let support = try fileManager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        return SideloadStore(root: support.appendingPathComponent(dirName, isDirectory: true), fileManager: fileManager)
    }

    private var bundlesRoot: URL { root.appendingPathComponent("bundles", isDirectory: true) }
    private var overlaysRoot: URL { root.appendingPathComponent("overlays", isDirectory: true) }

    func stationDir(for stationKey: String) -> URL {
        bundlesRoot.appendingPathComponent(Self.sanitizeKey(stationKey), isDirectory: true)
    }

    func bundleURL(stationKey: String, hash: String) -> URL {
        stationDir(for: stationKey).appendingPathComponent("\(hash).knznav")
    }

    func pointerURL(for stationKey: String) -> URL {
        stationDir(for: stationKey).appendingPathComponent(Self.activePointerName)
    }

    func readPointer(for stationKey: String) -> Pointer? {
        let url = pointerURL(for: stationKey)
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try? JSONDecoder().decode(Pointer.self, from: data)
    }

    /// Stages `source` into a unique `.tmp` file, calls `fsync`, validates via `validate`,
    /// atomically publishes immutable `<sha256>.knznav`, and atomically updates `active.json`.
    @discardableResult
    func install(
        stationKey: String,
        source: URL,
        sourceStamp: String? = nil,
        nowMs: Int64 = Int64(Date().timeIntervalSince1970 * 1000),
        validate: (URL) throws -> Void = SideloadStore.validateZipManifest
    ) throws -> InstallResult {
        let dir = stationDir(for: stationKey)
        try createProtectedDirectory(dir)

        let stamp = sourceStamp ?? Self.fileStamp(of: source, fileManager: fileManager)
        let existing = readPointer(for: stationKey)
        if let existing, let stamp, existing.sourceStamp == stamp || existing.rejectedStamp == stamp {
            let activeURL = bundleURL(stationKey: stationKey, hash: existing.active)
            if fileManager.fileExists(atPath: activeURL.path) {
                return InstallResult(hash: existing.active, url: activeURL, pointer: existing, reused: true)
            }
        }

        let tmp = dir.appendingPathComponent(".stage.\(UUID().uuidString).tmp")
        defer { try? fileManager.removeItem(at: tmp) }

        let hash = try copyFsyncAndHash(from: source, to: tmp)
        try validate(tmp)
        protect(tmp)

        let target = bundleURL(stationKey: stationKey, hash: hash)
        if !fileManager.fileExists(atPath: target.path) {
            try atomicRename(from: tmp, to: target)
        }

        let nextPrevious: String?
        if let existing {
            nextPrevious = existing.active == hash ? existing.previous : existing.active
        } else {
            nextPrevious = nil
        }
        let pointer = Pointer(active: hash, previous: nextPrevious, sourceStamp: stamp, rejectedStamp: nil, updatedAtMs: nowMs)
        try writePointerAtomically(pointer, in: dir)
        return InstallResult(hash: hash, url: target, pointer: pointer, reused: false)
    }

    /// Opens the active bundle for `stationKey` via `opener`. If opening fails and a healthy
    /// `previous` bundle exists, atomically persists the rollback pointer to `active.json`
    /// and opens `previous` so a corrupt sideload never bricks the app offline.
    func openWithRollback<T>(stationKey: String, opener: (URL) throws -> T) throws -> OpenResult<T> {
        guard let pointer = readPointer(for: stationKey) else {
            throw StoreError.notInstalled(stationKey)
        }
        let activeURL = bundleURL(stationKey: stationKey, hash: pointer.active)
        let firstError: Error
        do {
            let value = try opener(activeURL)
            return OpenResult(hash: pointer.active, url: activeURL, value: value, rolledBack: false)
        } catch {
            firstError = error
        }

        if let prevHash = pointer.previous, prevHash != pointer.active {
            let prevURL = bundleURL(stationKey: stationKey, hash: prevHash)
            if fileManager.fileExists(atPath: prevURL.path) {
                let value = try opener(prevURL)
                let rolled = Pointer(
                    active: prevHash,
                    previous: nil,
                    sourceStamp: nil,
                    rejectedStamp: pointer.sourceStamp,
                    updatedAtMs: Int64(Date().timeIntervalSince1970 * 1000)
                )
                try writePointerAtomically(rolled, in: stationDir(for: stationKey))
                return OpenResult(hash: prevHash, url: prevURL, value: value, rolledBack: true)
            }
        }
        throw firstError
    }

    /// Garbage-collects unreferenced `.knznav` bundles and stale `.tmp` files for `stationKey`.
    /// MUST ONLY be called after the previous map/session/package has been closed.
    /// Always retains `active`, `previous`, and every hash in `inUseHashes`.
    @discardableResult
    func gc(
        stationKey: String,
        inUseHashes: Set<String> = [],
        now: Date = Date(),
        staleTmpSeconds: TimeInterval = SideloadStore.staleTmpSeconds
    ) -> Int {
        let dir = stationDir(for: stationKey)
        guard let items = try? fileManager.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey]) else {
            return 0
        }
        let pointer = readPointer(for: stationKey)
        var keep = inUseHashes
        if let active = pointer?.active { keep.insert(active) }
        if let previous = pointer?.previous { keep.insert(previous) }

        var deleted = 0
        let staleCutoff = now.addingTimeInterval(-staleTmpSeconds)
        for item in items {
            if item.pathExtension == "knznav" {
                let hash = item.deletingPathExtension().lastPathComponent
                if !keep.contains(hash) {
                    if (try? fileManager.removeItem(at: item)) != nil { deleted += 1 }
                }
            } else if item.pathExtension == "tmp" {
                let modified = (try? item.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? Date.distantPast
                if modified < staleCutoff {
                    if (try? fileManager.removeItem(at: item)) != nil { deleted += 1 }
                }
            }
        }
        return deleted
    }

    /// Removes bundle directories for stations no longer present in Documents and not in use.
    func pruneRemovedStations(keepKeys: Set<String>, inUseKeys: Set<String> = []) {
        guard let dirs = try? fileManager.contentsOfDirectory(at: bundlesRoot, includingPropertiesForKeys: nil) else { return }
        let kept = Set(keepKeys.union(inUseKeys).map(Self.sanitizeKey))
        for dir in dirs where !kept.contains(dir.lastPathComponent) {
            try? fileManager.removeItem(at: dir)
        }
    }

    // MARK: Offline overlay.json persistence per station_id

    func overlayURL(for stationId: String) -> URL {
        overlaysRoot.appendingPathComponent("\(Self.sanitizeKey(stationId)).overlay.json")
    }

    /// Loads the last accepted offline `overlay.json` for `stationId`, or nil if none is stored.
    func loadOverlay(stationId: String) -> String? {
        let url = overlayURL(for: stationId)
        guard let text = try? String(contentsOf: url, encoding: .utf8),
              !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        return text
    }

    /// Clears any persisted offline `overlay.json` for `stationId`.
    func clearOverlay(stationId: String) {
        try? fileManager.removeItem(at: overlayURL(for: stationId))
    }

    /// What `acceptOverlay` did with an offline overlay.
    enum OverlayOutcome: Equatable {
        /// Not newer than the stored overlay, not for this station, malformed, or refused by core.
        case rejected
        /// Core applied it and it is the station's stored overlay.
        case saved
        /// Core applied it, but it could not be moved into place. The session shows it; the staged
        /// copy stays on disk and `openOverlay` offers it again on the next open.
        case appliedNotSaved
    }

    /// One lock for every store instance: the overlay files and sessions are process-wide.
    private static let overlayLock = NSLock()

    /// Offers an untrusted offline `overlayJSON` to `session` and stores it as the station's
    /// overlay when core applies it.
    ///
    /// Core lets an overlay without ordering metadata replace the one in force, so this checks
    /// first (`admits`) that the payload is for `stationId`, states its outages explicitly, and is
    /// provably newer than the stored overlay. The payload is staged (`tmp` + `fsync`) before core
    /// sees it, and calls are serialised so that a slower, older update cannot overwrite a newer
    /// stored file.
    @discardableResult
    func acceptOverlay(stationId: String, overlayJSON: String, session: JSONCaller) -> OverlayOutcome {
        Self.overlayLock.lock()
        defer { Self.overlayLock.unlock() }
        return acceptLocked(stationId: stationId, overlayJSON: overlayJSON, session: session)
    }

    /// Restores the last accepted overlay for `stationId` into a freshly opened `session`, then
    /// offers any update staged by an earlier run that was never moved into place, and any
    /// sideloaded `<stationId>.overlay.json` or `<entryTitle>.overlay.json` from `searchDirs`.
    /// The stored overlay is trusted as is, so data saved by earlier versions still loads.
    func openOverlay(stationId: String, entryTitle: String, searchDirs: [URL?], session: JSONCaller) {
        Self.overlayLock.lock()
        defer { Self.overlayLock.unlock() }
        if let stored = loadOverlay(stationId: stationId) {
            _ = try? session.call("overlay.apply", stored)
        }
        let prefix = stagePrefix(stationId)
        let staged = ((try? fileManager.contentsOfDirectory(at: overlaysRoot, includingPropertiesForKeys: [.contentModificationDateKey])) ?? [])
            .filter { $0.lastPathComponent.hasPrefix(prefix) && $0.pathExtension == "tmp" }
            .sorted { modificationDate($0) < modificationDate($1) }
        for url in staged {
            if let text = readCandidate(url) {
                acceptLocked(stationId: stationId, overlayJSON: text, session: session)
            }
            try? fileManager.removeItem(at: url)
        }
        let names = ["\(stationId).overlay.json", "\(entryTitle).overlay.json"]
        for case let dir? in searchDirs {
            for name in names {
                if let text = readCandidate(dir.appendingPathComponent(name)) {
                    acceptLocked(stationId: stationId, overlayJSON: text, session: session)
                }
            }
        }
    }

    /// Whether an untrusted `overlayJSON` may replace the overlay stored for `stationId`.
    private func admits(stationId: String, overlayJSON: String) -> Bool {
        guard let incoming = OverlayStamp.ofUpdate(overlayJSON, stationId: stationId) else { return false }
        guard let stored = loadOverlay(stationId: stationId), let current = OverlayStamp.of(stored) else { return true }
        let storedAtMs = Int64((modificationDate(overlayURL(for: stationId)).timeIntervalSince1970 * 1000).rounded(.down))
        return incoming.supersedes(current, storedAtMs: storedAtMs)
    }

    @discardableResult
    private func acceptLocked(stationId: String, overlayJSON: String, session: JSONCaller) -> OverlayOutcome {
        guard admits(stationId: stationId, overlayJSON: overlayJSON) else { return .rejected }
        let staged = overlaysRoot.appendingPathComponent("\(stagePrefix(stationId))\(UUID().uuidString).tmp")
        var keepStaged = false
        defer { if !keepStaged { try? fileManager.removeItem(at: staged) } }
        do {
            try createProtectedDirectory(overlaysRoot)
            try writeDataFsync(Data(overlayJSON.utf8), to: staged)
        } catch {
            return .rejected
        }
        protect(staged)
        guard let report = try? session.call("overlay.apply", overlayJSON),
              (try? JSONDecoder().decode(OverlayReport.self, from: Data(report.utf8)))?.applied == true else {
            return .rejected
        }
        if (try? atomicRename(from: staged, to: overlayURL(for: stationId))) != nil { return .saved }
        keepStaged = true
        return .appliedNotSaved
    }

    private func stagePrefix(_ stationId: String) -> String { ".\(Self.sanitizeKey(stationId)).overlay-" }

    private func modificationDate(_ url: URL) -> Date {
        (try? fileManager.attributesOfItem(atPath: url.path)[.modificationDate] as? Date) ?? .distantPast
    }

    private func readCandidate(_ url: URL) -> String? {
        guard let attrs = try? fileManager.attributesOfItem(atPath: url.path),
              (attrs[.type] as? FileAttributeType) == .typeRegular,
              let size = (attrs[.size] as? NSNumber)?.int64Value,
              size >= 2, size <= Self.maxOverlayBytes else {
            return nil
        }
        return try? String(contentsOf: url, encoding: .utf8)
    }

    /// The part of core's `overlay.apply` report that decides whether to persist.
    private struct OverlayReport: Decodable {
        let applied: Bool
    }

    // MARK: Helpers

    static func sanitizeKey(_ raw: String) -> String {
        let allowed = CharacterSet.alphanumerics.union(CharacterSet(charactersIn: "-_."))
        let cleaned = raw.trimmingCharacters(in: .whitespacesAndNewlines).unicodeScalars.map { scalar -> String in
            allowed.contains(scalar) ? String(scalar) : "_"
        }.joined().trimmingCharacters(in: CharacterSet(charactersIn: "."))
        return cleaned.isEmpty ? "default" : cleaned
    }

    /// Structural ZIP sanity check: verifies local file header magic (`PK\x03\x04`) and a
    /// `manifest.json` entry header so corrupt or truncated downloads are rejected before activation.
    static func validateZipManifest(at url: URL) throws {
        let handle = try FileHandle(forReadingFrom: url)
        defer { try? handle.close() }
        let fileSize = try handle.seekToEnd()
        guard fileSize >= 30 else {
            throw StoreError.invalidBundle("archive too small")
        }
        try handle.seek(toOffset: 0)
        let magic = try handle.read(upToCount: 4) ?? Data()
        guard magic == Data([0x50, 0x4B, 0x03, 0x04]) else {
            throw StoreError.invalidBundle("not a ZIP archive")
        }

        // Read the tail (up to 64 KiB + 22 B EOCD) and verify central directory lists `manifest.json`.
        let tailLen = min(fileSize, 65_560)
        try handle.seek(toOffset: fileSize - tailLen)
        let tail = try handle.readToEnd() ?? Data()
        let eocdSig = Data([0x50, 0x4B, 0x05, 0x06])
        guard let eocdRange = tail.range(of: eocdSig, options: .backwards) else {
            throw StoreError.invalidBundle("missing ZIP end-of-central-directory")
        }
        let eocdStart = eocdRange.lowerBound
        guard eocdStart + 22 <= tail.endIndex else {
            throw StoreError.invalidBundle("truncated ZIP end-of-central-directory")
        }
        let cdSize = readUInt32LE(tail, at: eocdStart + 12)
        let cdOffset = readUInt32LE(tail, at: eocdStart + 16)
        guard UInt64(cdOffset) + UInt64(cdSize) <= fileSize, cdSize > 0 else {
            throw StoreError.invalidBundle("corrupt ZIP central directory bounds")
        }
        try handle.seek(toOffset: UInt64(cdOffset))
        let cd = try handle.read(upToCount: Int(cdSize)) ?? Data()
        guard cd.count == Int(cdSize) else {
            throw StoreError.invalidBundle("truncated ZIP central directory")
        }

        var cursor = cd.startIndex
        var foundManifest = false
        while cursor + 46 <= cd.endIndex {
            guard cd[cursor] == 0x50, cd[cursor + 1] == 0x4B, cd[cursor + 2] == 0x01, cd[cursor + 3] == 0x02 else {
                throw StoreError.invalidBundle("corrupt ZIP central directory entry")
            }
            let uncompressedSize = readUInt32LE(cd, at: cursor + 24)
            let nameLen = Int(readUInt16LE(cd, at: cursor + 28))
            let extraLen = Int(readUInt16LE(cd, at: cursor + 30))
            let commentLen = Int(readUInt16LE(cd, at: cursor + 32))
            let nameStart = cursor + 46
            let nameEnd = nameStart + nameLen
            guard nameEnd + extraLen + commentLen <= cd.endIndex else {
                throw StoreError.invalidBundle("truncated ZIP central directory filename")
            }
            if let name = String(data: cd[nameStart..<nameEnd], encoding: .utf8), name == "manifest.json" {
                guard uncompressedSize > 0 else {
                    throw StoreError.invalidBundle("empty manifest.json")
                }
                foundManifest = true
                break
            }
            cursor = nameEnd + extraLen + commentLen
        }
        guard foundManifest else {
            throw StoreError.invalidBundle("missing manifest.json")
        }
    }

    private static func readUInt16LE(_ data: Data, at index: Data.Index) -> UInt16 {
        UInt16(data[index]) | (UInt16(data[index + 1]) << 8)
    }

    private static func readUInt32LE(_ data: Data, at index: Data.Index) -> UInt32 {
        UInt32(data[index])
            | (UInt32(data[index + 1]) << 8)
            | (UInt32(data[index + 2]) << 16)
            | (UInt32(data[index + 3]) << 24)
    }

    private static func fileStamp(of url: URL, fileManager: FileManager) -> String? {
        guard let attrs = try? fileManager.attributesOfItem(atPath: url.path) else { return nil }
        let size = (attrs[.size] as? NSNumber)?.int64Value ?? -1
        let modified = (attrs[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        return "\(size)-\(Int64(modified * 1000))"
    }

    private func createProtectedDirectory(_ dir: URL) throws {
        try fileManager.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.protectionKey: Packages.protection])
    }

    private func protect(_ url: URL) {
        try? fileManager.setAttributes([.protectionKey: Packages.protection], ofItemAtPath: url.path)
    }

    private func copyFsyncAndHash(from source: URL, to dest: URL) throws -> String {
        let reader = try FileHandle(forReadingFrom: source)
        defer { try? reader.close() }
        guard fileManager.createFile(atPath: dest.path, contents: nil, attributes: [.protectionKey: Packages.protection]) else {
            throw StoreError.posix(errno, "create staging file")
        }
        let writer = try FileHandle(forWritingTo: dest)
        defer { try? writer.close() }

        var hasher = SHA256()
        let chunkSize = 64 * 1024
        while true {
            let chunk = try reader.read(upToCount: chunkSize) ?? Data()
            if chunk.isEmpty { break }
            hasher.update(data: chunk)
            try writer.write(contentsOf: chunk)
        }
        if fsync(writer.fileDescriptor) != 0 {
            throw StoreError.posix(errno, "fsync")
        }
        let digest = hasher.finalize()
        return digest.map { String(format: "%02x", $0) }.joined()
    }

    private func writeDataFsync(_ data: Data, to dest: URL) throws {
        guard fileManager.createFile(atPath: dest.path, contents: nil, attributes: [.protectionKey: Packages.protection]) else {
            throw StoreError.posix(errno, "create temp file")
        }
        let writer = try FileHandle(forWritingTo: dest)
        defer { try? writer.close() }
        try writer.write(contentsOf: data)
        if fsync(writer.fileDescriptor) != 0 {
            throw StoreError.posix(errno, "fsync")
        }
    }

    private func writePointerAtomically(_ pointer: Pointer, in dir: URL) throws {
        let data = try JSONEncoder().encode(pointer)
        let tmp = dir.appendingPathComponent(".\(Self.activePointerName).\(UUID().uuidString).tmp")
        defer { try? fileManager.removeItem(at: tmp) }
        try writeDataFsync(data, to: tmp)
        protect(tmp)
        try atomicRename(from: tmp, to: dir.appendingPathComponent(Self.activePointerName))
    }

    private func atomicRename(from source: URL, to dest: URL) throws {
        guard rename(source.path, dest.path) == 0 else {
            throw StoreError.posix(errno, "rename")
        }
    }
}

/// The ordering metadata of an `overlay.json`, read the way core reads it: `overlay_seq` orders two
/// overlays when both carry one, otherwise `generated_at` (RFC 3339, to the millisecond) does.
struct OverlayStamp: Equatable {
    let seq: UInt64?
    let generatedAtMs: Int64?

    /// Whether this update is provably newer than `current`, the stored overlay accepted at
    /// `storedAtMs`. Core would let an update in whenever the two cannot be ordered; here that
    /// update is refused, except that a dated update may replace an undated overlay stored by an
    /// earlier version once it was generated after that overlay was stored.
    func supersedes(_ current: OverlayStamp, storedAtMs: Int64) -> Bool {
        if let seq, let currentSeq = current.seq { return seq > currentSeq }
        if let generatedAtMs, let currentAt = current.generatedAtMs { return generatedAtMs > currentAt }
        if let generatedAtMs, current.seq == nil, current.generatedAtMs == nil { return generatedAtMs > storedAtMs }
        return false
    }

    /// The stamp of a stored overlay, or nil if it is not a JSON object with usable stamps.
    static func of(_ json: String) -> OverlayStamp? {
        parseObject(json).flatMap(stamp(of:))
    }

    /// The stamp of an untrusted update for `stationId`, or nil unless it names that station,
    /// lists its `outages` (an empty list is an explicit all-clear), and carries an ordering stamp.
    static func ofUpdate(_ json: String, stationId: String) -> OverlayStamp? {
        guard Int64(json.utf8.count) <= SideloadStore.maxOverlayBytes,
              let obj = parseObject(json),
              let station = obj["station_id"] as? String, station == stationId,
              obj["outages"] is [Any],
              let stamp = stamp(of: obj),
              stamp.seq != nil || stamp.generatedAtMs != nil else {
            return nil
        }
        return stamp
    }

    private static func parseObject(_ json: String) -> [String: Any]? {
        (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any]
    }

    private static func stamp(of obj: [String: Any]) -> OverlayStamp? {
        var seq: UInt64?
        switch obj["overlay_seq"] {
        case nil, is NSNull: seq = nil
        case let number as NSNumber:
            // Core reads only non-negative integers; booleans and decimals also bridge to NSNumber.
            let kind = String(cString: number.objCType)
            guard CFGetTypeID(number) != CFBooleanGetTypeID(), kind != "d", kind != "f",
                  let exact = UInt64(number.stringValue) else { return nil }
            seq = exact
        default: return nil
        }
        var generated: Int64?
        switch obj["generated_at"] {
        case nil, is NSNull: generated = nil
        case let text as String:
            guard let ms = parseRFC3339(text) else { return nil }
            generated = ms
        default: return nil
        }
        return OverlayStamp(seq: seq, generatedAtMs: generated)
    }

    /// Unix milliseconds of an RFC 3339 timestamp; the same grammar as core's `parse_rfc3339`.
    static func parseRFC3339(_ text: String) -> Int64? {
        let b = Array(text.utf8)
        guard b.count >= 20 else { return nil }
        func num(_ from: Int, _ to: Int) -> Int64? {
            guard to <= b.count, from < to else { return nil }
            var acc: Int64 = 0
            for c in b[from..<to] {
                guard c >= 0x30, c <= 0x39 else { return nil }
                acc = acc * 10 + Int64(c - 0x30)
            }
            return acc
        }
        guard let year = num(0, 4), let month = num(5, 7), let day = num(8, 10),
              let hour = num(11, 13), let minute = num(14, 16), let second = num(17, 19) else { return nil }
        guard b[4] == UInt8(ascii: "-"), b[7] == UInt8(ascii: "-"),
              [UInt8(ascii: "T"), UInt8(ascii: "t"), UInt8(ascii: " ")].contains(b[10]),
              b[13] == UInt8(ascii: ":"), b[16] == UInt8(ascii: ":") else { return nil }
        guard (1...12).contains(month), (1...31).contains(day), hour <= 23, minute <= 59, second <= 60 else { return nil }
        func isDigit(_ i: Int) -> Bool { i < b.count && b[i] >= 0x30 && b[i] <= 0x39 }
        var i = 19
        var millis: Int64 = 0
        let scale: [Int64] = [100, 10, 1]
        if i < b.count, b[i] == UInt8(ascii: ".") {
            i += 1
            let start = i
            while isDigit(i) {
                if i - start < 3 { millis += Int64(b[i] - 0x30) * scale[i - start] }
                i += 1
            }
            guard i > start else { return nil }
        }
        guard i < b.count else { return nil }
        let offsetMin: Int64
        switch b[i] {
        case UInt8(ascii: "Z"), UInt8(ascii: "z"):
            guard i + 1 == b.count else { return nil }
            offsetMin = 0
        case UInt8(ascii: "+"), UInt8(ascii: "-"):
            guard i + 6 == b.count, b[i + 3] == UInt8(ascii: ":"),
                  let h = num(i + 1, i + 3), let m = num(i + 4, i + 6), h <= 23, m <= 59 else { return nil }
            offsetMin = (h * 60 + m) * (b[i] == UInt8(ascii: "-") ? -1 : 1)
        default:
            return nil
        }
        let y = month <= 2 ? year - 1 : year
        let era = (y >= 0 ? y : y - 399) / 400
        let yoe = y - era * 400
        let doy = (153 * (month + (month > 2 ? -3 : 9)) + 2) / 5 + day - 1
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy
        let days = era * 146_097 + doe - 719_468
        return (days * 86_400 + hour * 3_600 + minute * 60 + second - offsetMin * 60) * 1_000 + millis
    }
}

/// What `acceptOverlayReporting` did, and core's `overlay.apply` report when the overlay took.
struct AcceptedOverlay: Equatable {
    let outcome: SideloadStore.OverlayOutcome
    let report: String?
}

/// Records core's `overlay.apply` report on its way back to the store.
private final class OverlayReportTap: JSONCaller {
    private let session: JSONCaller
    private(set) var report: String?

    init(_ session: JSONCaller) { self.session = session }

    func call(_ method: String, _ payload: String) throws -> String {
        let reply = try session.call(method, payload)
        if method == "overlay.apply" { report = reply }
        return reply
    }
}

extension SideloadStore {
    /// `acceptOverlay`, also returning core's `overlay.apply` report when core applied the overlay
    /// (saved or not). The report carries what the overlay did to a trip in progress: the
    /// replanned or withdrawn route, and the trip's one-shot cues about it.
    func acceptOverlayReporting(stationId: String, overlayJSON: String, session: JSONCaller) -> AcceptedOverlay {
        let tap = OverlayReportTap(session)
        let outcome = acceptOverlay(stationId: stationId, overlayJSON: overlayJSON, session: tap)
        return AcceptedOverlay(outcome: outcome, report: outcome == .rejected ? nil : tap.report)
    }
}
