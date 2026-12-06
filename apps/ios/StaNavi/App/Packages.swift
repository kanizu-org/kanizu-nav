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
///
/// A package in Documents is never opened where it lies: Finder and the Files
/// app may write over it at any time, and an open package must stay unmodified
/// (`knz_ffi.h`). It is copied into Application Support first (`openableCopy`).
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
        // Private copies of packages that are no longer in Documents: the user cannot see or delete them.
        if let support = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first {
            let opened = support.appendingPathComponent("opened", isDirectory: true)
            let kept = Set(mine.map { $0.lastPathComponent })
            for dir in (try? fileManager.contentsOfDirectory(at: opened, includingPropertiesForKeys: nil)) ?? []
            where !kept.contains(dir.lastPathComponent) {
                try? fileManager.removeItem(at: dir)
            }
        }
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

    /// A private copy of a package from Documents, in Application Support, to open instead of the original.
    /// Named after the original's size and modification time, so an unchanged file reuses its copy and a
    /// changed one gets a new copy; older copies of the same file are removed (an open one stays readable
    /// through its mapping until closed).
    static func openableCopy(of source: URL, fileManager: FileManager = .default) throws -> URL {
        let support = try fileManager.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        let dir = support.appendingPathComponent("opened", isDirectory: true).appendingPathComponent(source.lastPathComponent, isDirectory: true)
        try fileManager.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.protectionKey: protection])
        let attributes = try fileManager.attributesOfItem(atPath: source.path)
        let size = (attributes[.size] as? NSNumber)?.int64Value ?? -1
        let modified = (attributes[.modificationDate] as? Date)?.timeIntervalSince1970 ?? 0
        let target = dir.appendingPathComponent("\(size)-\(Int64(modified * 1000)).knznav")
        if !fileManager.fileExists(atPath: target.path) {
            try installAtomically(source, to: target, fileManager: fileManager)
        }
        let siblings = (try? fileManager.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)) ?? []
        for old in siblings where old.pathExtension == "knznav" && old.lastPathComponent != target.lastPathComponent {
            try? fileManager.removeItem(at: old)
        }
        return target
    }

    /// Removes the temporary files an install interrupted by a crash or a kill left behind.
    /// Call it once at launch, before anything installs.
    static func removeStaleTemporaries(fileManager: FileManager = .default) {
        guard let support = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask).first,
              let files = fileManager.enumerator(at: support, includingPropertiesForKeys: nil) else { return }
        for case let url as URL in files {
            let name = url.lastPathComponent
            if name.hasPrefix("."), name.hasSuffix(".tmp") { try? fileManager.removeItem(at: url) }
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
