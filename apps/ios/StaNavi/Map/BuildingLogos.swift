import CoreGraphics
import Foundation
import ImageIO
import UIKit

/// Building logo sizing and aspect-fit geometry matching the web map (`buildingLabels.ts`).
enum BuildingLogoLayout {
    /// Logo square box edge in logical points (`LOGO_PT`).
    static let logoPt: CGFloat = 16
    /// Gap between the logo box and the building name in logical points (`LOGO_GAP_PT`).
    static let logoGapPt: CGFloat = 4

    struct LogoBox: Equatable {
        let x: CGFloat
        let y: CGFloat
        let width: CGFloat
        let height: CGFloat
    }

    struct SpriteLayout: Equatable {
        let size: CGSize
        let lead: CGFloat
        let logoBox: CGFloat
    }

    /// Aspect-fits a source image of `naturalWidth × naturalHeight` centered inside a `box × box` square.
    static func fitLogoBox(naturalWidth: CGFloat, naturalHeight: CGFloat, box: CGFloat) -> LogoBox {
        guard naturalWidth > 0, naturalHeight > 0, naturalWidth.isFinite, naturalHeight.isFinite else {
            return LogoBox(x: 0, y: 0, width: box, height: box)
        }
        let scale = min(box / naturalWidth, box / naturalHeight)
        let width = naturalWidth * scale
        let height = naturalHeight * scale
        return LogoBox(
            x: (box - width) * 0.5,
            y: (box - height) * 0.5,
            width: width,
            height: height
        )
    }

    /// Computes the logical point size and leading offset for a haloed label sprite.
    /// When `hasLogo` is true, reserves the `16 pt` logo box + `4 pt` gap on the left
    /// and ensures the sprite height fits at least the `16 pt` logo box.
    static func spriteLayout(
        textSize: CGSize,
        haloPad: CGFloat,
        poiDot: Bool,
        hasLogo: Bool
    ) -> SpriteLayout {
        let logoBox: CGFloat = hasLogo ? logoPt : 0
        let lead: CGFloat
        if hasLogo {
            lead = logoPt + logoGapPt
        } else if poiDot {
            lead = 11
        } else {
            lead = 0
        }
        let contentHeight = hasLogo ? max(textSize.height, logoBox) : textSize.height
        let size = CGSize(
            width: max(ceil(lead + textSize.width + haloPad * 2), 1),
            height: max(ceil(contentHeight + haloPad * 2), 1)
        )
        return SpriteLayout(size: size, lead: lead, logoBox: logoBox)
    }
}

/// Decodes PNG building logos returned by `map.label_logo` to small, fully decoded thumbnails.
/// Missing, non-PNG (including SVG), corrupt base64, truncated, and undecodable payloads return `nil`.
enum BuildingLogoDecoder {
    /// Android's bound (16 dp at xxxhdpi); a 16 pt logo needs 48 pixels at 3×, however large the PNG.
    static let maxPixelSize = 64

    private static let pngSignature: [UInt8] = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A]
    /// The zero-length `IEND` chunk with its CRC, which ends every complete PNG.
    private static let pngTrailer: [UInt8] = [0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82]

    /// True when `data` starts with the PNG signature and ends with the `IEND` chunk.
    static func isPng(_ data: Data) -> Bool {
        data.count >= pngSignature.count + pngTrailer.count
            && data.prefix(pngSignature.count).elementsEqual(pngSignature)
            && data.suffix(pngTrailer.count).elementsEqual(pngTrailer)
    }

    static func decodePng(reply: LabelLogoReply?) -> UIImage? {
        guard let logo = reply?.logo else { return nil }
        guard logo.mime.lowercased() == "image/png" else { return nil }
        let trimmed = logo.base64.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let data = Data(base64Encoded: trimmed) else { return nil }
        guard isPng(data), let thumbnail = thumbnail(data) else { return nil }
        return UIImage(cgImage: thumbnail)
    }

    /// Decodes `data` straight to pixels that fit `maxPixelSize` on the long side, keeping the
    /// aspect ratio and never upscaling, so drawing the label never decodes the image.
    static func thumbnail(_ data: Data) -> CGImage? {
        guard let source = CGImageSourceCreateWithData(data as CFData, nil),
              CGImageSourceGetStatus(source) == .statusComplete,
              CGImageSourceGetStatusAtIndex(source, 0) == .statusComplete,
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = (properties[kCGImagePropertyPixelWidth] as? NSNumber)?.intValue,
              let height = (properties[kCGImagePropertyPixelHeight] as? NSNumber)?.intValue,
              width > 0, height > 0 else { return nil }
        let fit = HeroPhotoDecoding.fitWithin(width, height, maxW: maxPixelSize, maxH: maxPixelSize)
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: max(fit.width, fit.height),
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }
}

/// Per-package cache of decoded PNG building logos keyed by the catalog's `logo` path.
/// Fetches and decodes each unique path at most once per package generation (memoizing
/// missing, SVG, and broken payloads) and drops all entries when the package changes.
final class BuildingLogoCache {
    private enum Entry {
        case image(UIImage)
        case missing
    }

    private var generation: UInt64?
    private var entries: [String: Entry] = [:]

    func resetIfNeeded(generation: UInt64) {
        if self.generation != generation {
            entries.removeAll(keepingCapacity: false)
            self.generation = generation
        }
    }

    /// Fetches and decodes every unique building logo referenced in `catalog` for `generation`.
    /// Intended to run off the drawing path (during package load).
    func loadAll(
        generation: UInt64,
        catalog: [LabelInfo],
        fetch: (Int) -> String?
    ) -> [String: UIImage] {
        resetIfNeeded(generation: generation)
        for info in catalog {
            guard info.isBuilding, let rawPath = info.logo else { continue }
            let trimmed = rawPath.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else { continue }
            if entries[rawPath] != nil { continue }
            if let raw = fetch(info.labelId),
               let reply = try? KnzJSON.decode(LabelLogoReply.self, raw),
               let image = BuildingLogoDecoder.decodePng(reply: reply) {
                entries[rawPath] = .image(image)
            } else {
                entries[rawPath] = .missing
            }
        }
        return snapshot()
    }

    func snapshot() -> [String: UIImage] {
        var out: [String: UIImage] = [:]
        out.reserveCapacity(entries.count)
        for (path, entry) in entries {
            if case let .image(image) = entry {
                out[path] = image
            }
        }
        return out
    }

    func clear() {
        entries.removeAll(keepingCapacity: false)
        generation = nil
    }
}
