import Foundation

/// Which package files have passed a full verify, as they were then: a file
/// opens with `.full` the first time, or when its size or modification time
/// changed since, and with `.index` (the archive's index and manifest, not
/// every byte) on later opens. A failed open forgets the file, so the next
/// open verifies it in full again; a failed full verify refuses the package
/// as before. The marks (path → stamp) live in the user defaults.
enum VerifiedPackages {
    static let key = "KNZVerifiedPackages"

    /// Opens `url` through `open`, with the mode it needs now, and remembers a full verify that passed.
    static func open<T>(
        _ url: URL,
        defaults: UserDefaults = .standard,
        fileManager: FileManager = .default,
        _ open: (Knz.Verify) throws -> T
    ) throws -> T {
        let path = url.path
        let before = stamp(of: path, fileManager: fileManager)
        let verify: Knz.Verify = before != nil && stored(defaults)[path] == before ? .index : .full
        let opened: T
        do {
            opened = try open(verify)
        } catch {
            var marks = stored(defaults)
            marks.removeValue(forKey: path)
            defaults.set(marks, forKey: key)
            throw error
        }
        // Remembered only for the bytes that were verified: not if the file changed under the open.
        if verify == .full, let before, stamp(of: path, fileManager: fileManager) == before {
            var marks = stored(defaults).filter { fileManager.fileExists(atPath: $0.key) }
            marks[path] = before
            defaults.set(marks, forKey: key)
        }
        return opened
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
