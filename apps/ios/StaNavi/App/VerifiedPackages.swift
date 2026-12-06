import Foundation

/// Which package files have passed a full verify, as they were then: a file
/// opens with `.full` the first time, or when its size or modification time
/// changed since, and with `.index` on later opens. The marks (path → stamp)
/// live in the user defaults.
///
/// What an index open checks: the archive's index, the manifest and the JSON
/// entries it parses (the graph, the POIs, the levels). It hashes no mesh: a
/// GLB damaged in place with the same size and modification time opens. The
/// mark is therefore written only once the map was built from the package as
/// well (which decodes every mesh), and forgotten whenever an open, a map
/// build or a later renderer build fails (`forget`), so the next open
/// verifies every byte again. A failed full verify refuses the package as
/// before.
enum VerifiedPackages {
    static let key = "KNZVerifiedPackages"

    /// Opens `url` through `open`, with the mode it needs now, and remembers a full verify that passed.
    static func open<T>(
        _ url: URL,
        defaults: UserDefaults = .standard,
        fileManager: FileManager = .default,
        _ open: (Knz.Verify) throws -> T
    ) throws -> T {
        try self.open(url, defaults: defaults, fileManager: fileManager, open, then: { $0 })
    }

    /// Opens `url` through `open`, with the mode it needs now, then `build`s with what it opened.
    /// A full verify is remembered once both passed; a failure of either forgets the file. `build`
    /// closes what `open` returned if it fails.
    static func open<P, T>(
        _ url: URL,
        defaults: UserDefaults = .standard,
        fileManager: FileManager = .default,
        _ open: (Knz.Verify) throws -> P,
        then build: (P) throws -> T
    ) throws -> T {
        let path = url.path
        let before = stamp(of: path, fileManager: fileManager)
        let verify: Knz.Verify = before != nil && stored(defaults)[path] == before ? .index : .full
        let built: T
        do {
            built = try build(try open(verify))
        } catch {
            forget(url, defaults: defaults)
            throw error
        }
        // Remembered only for the bytes that were verified: not if the file changed under the open.
        if verify == .full, let before, stamp(of: path, fileManager: fileManager) == before {
            var marks = stored(defaults).filter { fileManager.fileExists(atPath: $0.key) }
            marks[path] = before
            defaults.set(marks, forKey: key)
        }
        return built
    }

    /// The next open of `url` verifies every byte: something built from it failed.
    static func forget(_ url: URL, defaults: UserDefaults = .standard) {
        var marks = stored(defaults)
        marks.removeValue(forKey: url.path)
        defaults.set(marks, forKey: key)
    }

    private static func stored(_ defaults: UserDefaults) -> [String: String] {
        defaults.dictionary(forKey: key) as? [String: String] ?? [:]
    }

    private static func stamp(of path: String, fileManager: FileManager) -> String? {
        guard let attributes = try? fileManager.attributesOfItem(atPath: path),
              let size = (attributes[.size] as? NSNumber)?.int64Value,
              let modified = attributes[.modificationDate] as? Date
        else { return nil }
        return "\(size):\(Int64((modified.timeIntervalSince1970 * 1000).rounded()))"
    }
}
