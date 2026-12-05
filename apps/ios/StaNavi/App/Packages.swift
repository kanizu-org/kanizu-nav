import Foundation

/// A `.knznav` the app can open: one of the bundled synthetic fixtures, or one copied into Documents.
struct PackageEntry: Identifiable, Hashable {
    let url: URL
    let bundled: Bool

    var id: URL { url }
    var title: String { url.deletingPathExtension().lastPathComponent }
}

/// Where `.knznav` packages come from, and how they are stored (ADR-02).
///
/// A package is memory-mapped while open, so its file is never rewritten in
/// place: a new copy is written beside it and renamed over it, which leaves an
/// open mapping on the old inode. Every installed file carries
/// `completeUntilFirstUserAuthentication` protection, so a mapping stays
/// readable while the phone is locked during a trip instead of faulting
/// (SIGBUS) when the key is evicted.
enum Packages {
    static let protection = FileProtectionType.completeUntilFirstUserAuthentication

    /// The bundled synthetic fixtures first, then whatever is in Documents.
    static func list(bundle: Bundle = .main, fileManager: FileManager = .default) -> [PackageEntry] {
        let bundled = (try? installBundled(from: bundle, fileManager: fileManager)) ?? []
        let documents = fileManager.urls(for: .documentDirectory, in: .userDomainMask).first
        let copied = documents.flatMap { try? fileManager.contentsOfDirectory(at: $0, includingPropertiesForKeys: nil) } ?? []
        let mine = copied
            .filter { $0.pathExtension == "knznav" }
            .sorted { $0.lastPathComponent < $1.lastPathComponent }
        for url in mine { protect(url, fileManager: fileManager) }
        return bundled.map { PackageEntry(url: $0, bundled: true) } + mine.map { PackageEntry(url: $0, bundled: false) }
    }

    /// Copies the fixtures out of the app bundle into Application Support,
    /// replacing any copy whose sidecar stamp does not match the bundled file.
    static func installBundled(from bundle: Bundle, fileManager: FileManager = .default) throws -> [URL] {
        guard let source = bundle.url(forResource: "fixtures", withExtension: nil) else { return [] }
        let names = try fileManager.contentsOfDirectory(atPath: source.path).filter { $0.hasSuffix(".knznav") }.sorted()
        let support = try fileManager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        let dir = support.appendingPathComponent("fixtures", isDirectory: true)
        try fileManager.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.protectionKey: protection])
        return try names.map { name in
            let from = source.appendingPathComponent(name)
            let target = dir.appendingPathComponent(name)
            let stampFile = dir.appendingPathComponent("\(name).stamp")
            let stamp = try self.stamp(of: from, bundle: bundle, fileManager: fileManager)
            let current = try? String(contentsOf: stampFile, encoding: .utf8)
            if !fileManager.fileExists(atPath: target.path) || current != stamp {
                try installAtomically(from, to: target, fileManager: fileManager)
                // Stamped only once the copy is in place: a crash in between recopies rather than trusting a stale file.
                try Data(stamp.utf8).write(to: stampFile, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
            } else {
                protect(target, fileManager: fileManager)
            }
            return target
        }
    }

    /// The bundle's version, and the bundled file's size and modification time: any rebuild of the app changes it.
    private static func stamp(of url: URL, bundle: Bundle, fileManager: FileManager) throws -> String {
        let attributes = try fileManager.attributesOfItem(atPath: url.path)
        let size = (attributes[.size] as? NSNumber)?.int64Value ?? -1
        let modified = (attributes[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        let version = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "0"
        return "\(version)-\(size)-\(Int64(modified * 1000))"
    }

    /// A unique temporary file in the target's directory, protected, then renamed over the target.
    static func installAtomically(_ source: URL, to target: URL, fileManager: FileManager = .default) throws {
        let tmp = target.deletingLastPathComponent().appendingPathComponent(".\(target.lastPathComponent).\(UUID().uuidString).tmp")
        defer { try? fileManager.removeItem(at: tmp) }
        try fileManager.copyItem(at: source, to: tmp)
        try fileManager.setAttributes([.protectionKey: protection], ofItemAtPath: tmp.path)
        guard rename(tmp.path, target.path) == 0 else {
            throw CocoaError(.fileWriteUnknown, userInfo: [NSFilePathErrorKey: target.path, NSUnderlyingErrorKey: POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO)])
        }
    }

    private static func protect(_ url: URL, fileManager: FileManager) {
        try? fileManager.setAttributes([.protectionKey: protection], ofItemAtPath: url.path)
    }
}
