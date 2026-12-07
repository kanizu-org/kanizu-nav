import CoreGraphics
import Foundation
import ImageIO

/// Hero photos from the place-content sidecar, decoded as thumbnails that fit 800×450
/// (`CGImageSourceCreateThumbnailAtIndex`) and kept in a least-recently-used cache
/// budgeted at 6 MiB of decoded pixels. Keys carry the sidecar's token
/// (`PlaceContent.heroKey`), and the cache is emptied whenever the station or its
/// sidecar changes.
@MainActor
final class HeroPhotoCache {
    struct Photo {
        let image: CGImage?
        let bytes: Int

        init(image: CGImage?, bytes: Int) {
            self.image = image
            self.bytes = max(1, bytes)
        }

        init(image: CGImage) {
            self.init(image: image, bytes: image.bytesPerRow * image.height)
        }
    }

    let budget: Int
    private var entries: [String: Photo] = [:]
    /// Least recently used first.
    private var order: [String] = []
    private(set) var totalBytes = 0

    init(budget: Int = HeroPhotoDecoding.maxBytes) {
        self.budget = budget
    }

    var count: Int { entries.count }

    /// The photo of `key`, marked most recently used.
    func get(_ key: String) -> Photo? {
        guard let photo = entries[key] else { return nil }
        touch(key)
        return photo
    }

    /// The photo of `key` without changing its recency.
    func peek(_ key: String) -> Photo? { entries[key] }

    func put(_ key: String, _ photo: Photo) {
        if let old = entries[key] {
            totalBytes -= old.bytes
            order.removeAll { $0 == key }
        }
        entries[key] = photo
        order.append(key)
        totalBytes += photo.bytes
        while totalBytes > budget, let oldest = order.first, oldest != key {
            order.removeFirst()
            if let evicted = entries.removeValue(forKey: oldest) { totalBytes -= evicted.bytes }
        }
    }

    func clear() {
        entries.removeAll()
        order.removeAll()
        totalBytes = 0
    }

    private func touch(_ key: String) {
        order.removeAll { $0 == key }
        order.append(key)
    }
}

/// The cache's budget and the decode into it; free of the main actor, so photos decode off it.
enum HeroPhotoDecoding {
    static let maxBytes = 6 * 1024 * 1024
    static let maxWidth = 800
    static let maxHeight = 450

    /// The largest size within `maxW × maxH` keeping the aspect ratio; never upscales.
    static func fitWithin(_ width: Int, _ height: Int, maxW: Int = maxWidth, maxH: Int = maxHeight) -> (width: Int, height: Int) {
        guard width > 0, height > 0 else { return (0, 0) }
        let scale = min(1.0, min(Double(maxW) / Double(width), Double(maxH) / Double(height)))
        return (max(1, Int((Double(width) * scale).rounded())), max(1, Int((Double(height) * scale).rounded())))
    }

    /// Decodes `data` straight to a thumbnail that fits 800×450, never the full-size image.
    static func decode(_ data: Data) -> CGImage? {
        guard !data.isEmpty, let source = CGImageSourceCreateWithData(data as CFData, nil),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = (properties[kCGImagePropertyPixelWidth] as? NSNumber)?.intValue,
              let height = (properties[kCGImagePropertyPixelHeight] as? NSNumber)?.intValue else { return nil }
        // EXIF orientations 5–8 turn the image a quarter: the thumbnail is upright, so fit the turned size.
        let orientation = (properties[kCGImagePropertyOrientation] as? NSNumber)?.intValue ?? 1
        let fit = orientation >= 5 && orientation <= 8 ? fitWithin(height, width) : fitWithin(width, height)
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: max(fit.width, fit.height),
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}
