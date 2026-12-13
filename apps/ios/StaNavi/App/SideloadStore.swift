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

    /// Applies `overlayJSON` to `session` and stores it as the station's last accepted overlay.
    ///
    /// Core validates the payload, the station and the sequence; only a report with
    /// `applied == true` replaces the stored file. The replacement is staged (`tmp` + `fsync`)
    /// before core sees it, so a failed write leaves both the session and storage on the last
    /// accepted overlay. Returns true when core accepted the overlay.
    @discardableResult
    func acceptOverlay(stationId: String, overlayJSON: String, session: JSONCaller) -> Bool {
        let tmp = overlaysRoot.appendingPathComponent(".overlay.\(UUID().uuidString).tmp")
        defer { try? fileManager.removeItem(at: tmp) }
        do {
            try createProtectedDirectory(overlaysRoot)
            try writeDataFsync(Data(overlayJSON.utf8), to: tmp)
        } catch {
            return false
        }
        protect(tmp)
        guard let report = try? session.call("overlay.apply", overlayJSON),
              (try? JSONDecoder().decode(OverlayReport.self, from: Data(report.utf8)))?.applied == true else {
            return false
        }
        // Core now holds this overlay; a failed rename leaves the previous file for the next launch.
        try? atomicRename(from: tmp, to: overlayURL(for: stationId))
        return true
    }

    /// Restores the last accepted overlay for `stationId` into a freshly opened `session`, then
    /// offers a sideloaded `<stationId>.overlay.json` or `<entryTitle>.overlay.json` from
    /// `searchDirs`. Restoring first lets core reject a sidecar that is older than, or not for,
    /// the overlay already in force, so a bad sidecar never displaces it.
    func openOverlay(stationId: String, entryTitle: String, searchDirs: [URL?], session: JSONCaller) {
        if let stored = loadOverlay(stationId: stationId) {
            _ = try? session.call("overlay.apply", stored)
        }
        let candidates = ["\(stationId).overlay.json", "\(entryTitle).overlay.json"]
        for case let dir? in searchDirs {
            for name in candidates {
                let candidate = dir.appendingPathComponent(name)
                guard let attrs = try? fileManager.attributesOfItem(atPath: candidate.path),
                      let size = (attrs[.size] as? NSNumber)?.int64Value,
                      size >= 2, size <= Self.maxOverlayBytes,
                      let text = try? String(contentsOf: candidate, encoding: .utf8) else {
                    continue
                }
                if acceptOverlay(stationId: stationId, overlayJSON: text, session: session) { return }
            }
        }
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
