import CoreGraphics
import CoreImage
import UIKit
import XCTest
@testable import StaNavi

@MainActor
final class LabelBitmapCacheTests: XCTestCase {
    /// Builds a guaranteed 32-bit RGBA `UIImage` (`width * height * 4` bytes at `@1x`) via `CGContext`
    /// so iOS 18 `UIGraphicsImageRenderer` grayscale/format optimizations cannot shrink `bytesPerRow`.
    private func makeImage(width: Int, height: Int, scale: CGFloat = 1) throws -> UIImage {
        let pixelWidth = max(Int((CGFloat(width) * scale).rounded()), 1)
        let pixelHeight = max(Int((CGFloat(height) * scale).rounded()), 1)
        let bytesPerRow = pixelWidth * 4
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        let bitmapInfo = CGImageAlphaInfo.premultipliedLast.rawValue
        let ctx = try XCTUnwrap(
            CGContext(
                data: nil,
                width: pixelWidth,
                height: pixelHeight,
                bitsPerComponent: 8,
                bytesPerRow: bytesPerRow,
                space: colorSpace,
                bitmapInfo: bitmapInfo
            )
        )
        ctx.setFillColor(red: 0.1, green: 0.4, blue: 0.8, alpha: 1.0)
        ctx.fill(CGRect(x: 0, y: 0, width: pixelWidth, height: pixelHeight))
        let cgImage = try XCTUnwrap(ctx.makeImage())
        return UIImage(cgImage: cgImage, scale: scale, orientation: .up)
    }

    func testStrictFourMiBLRUEvictionAndOverwriteAccounting() throws {
        let cache = LabelBitmapCache()
        XCTAssertEqual(cache.maxBytes, 4 * 1024 * 1024)
        cache.invalidateIfNeeded(generation: 1, theme: 0, locale: 0, dpr: 200)

        // Each 512x512 @1x RGBA image costs ~1 MiB (512 * 512 * 4 = 1,048,576 bytes).
        let img = try makeImage(width: 512, height: 512, scale: 1)
        let cost = LabelBitmapCache.byteCost(of: img)
        XCTAssertGreaterThanOrEqual(cost, 1024 * 1024)

        let k1 = LabelBitmapCache.Key(labelId: 1, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1)
        let k2 = LabelBitmapCache.Key(labelId: 2, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1)
        let k3 = LabelBitmapCache.Key(labelId: 3, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1)
        let k4 = LabelBitmapCache.Key(labelId: 4, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1)
        let k5 = LabelBitmapCache.Key(labelId: 5, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1)

        cache.set(k1, image: img)
        cache.set(k2, image: img)
        cache.set(k3, image: img)
        cache.set(k4, image: img)
        XCTAssertLessThanOrEqual(cache.totalBytes, LabelBitmapCache.maxBytes)

        // Touch k1 so it becomes MRU and k2 becomes LRU.
        XCTAssertNotNil(cache.get(k1))
        cache.set(k5, image: img)

        XCTAssertLessThanOrEqual(cache.totalBytes, LabelBitmapCache.maxBytes)
        XCTAssertNotNil(cache.get(k1), "recently used entry stays resident")
        XCTAssertNil(cache.get(k2), "least recently used entry evicted")
        XCTAssertNotNil(cache.get(k5), "newest entry inserted")

        // Overwriting an existing key replaces bytes instead of double-counting.
        let beforeOverwrite = cache.totalBytes
        cache.set(k5, image: img)
        XCTAssertEqual(cache.totalBytes, beforeOverwrite)
    }

    func testKeyEqualitySelectedFontScaleAndInvalidation() throws {
        let cache = LabelBitmapCache()
        cache.invalidateIfNeeded(generation: 10, theme: 0, locale: 0, dpr: 300)

        let small = try makeImage(width: 16, height: 16, scale: 1)
        let large = try makeImage(width: 32, height: 16, scale: 1)
        let selectedImg = try makeImage(width: 24, height: 16, scale: 1)

        let kBase = LabelBitmapCache.Key(labelId: 7, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1.0)
        let kSelected = LabelBitmapCache.Key(labelId: 7, degrade: MapFrame.degradeFull, routeFloor: false, selected: true, fontScale: 1.0)
        let kScaled = LabelBitmapCache.Key(labelId: 7, degrade: MapFrame.degradeFull, routeFloor: false, selected: false, fontScale: 1.3)
        let kRoute = LabelBitmapCache.Key(labelId: 7, degrade: MapFrame.degradeFull, routeFloor: true, selected: false, fontScale: 1.0)

        cache.set(kBase, image: small)
        cache.set(kSelected, image: selectedImg)
        cache.set(kScaled, image: large)
        cache.set(kRoute, image: small)

        XCTAssertEqual(cache.count, 4)
        XCTAssertEqual(cache.get(kBase)?.size, CGSize(width: 16, height: 16))
        XCTAssertEqual(cache.get(kSelected)?.size, CGSize(width: 24, height: 16))
        XCTAssertEqual(cache.get(kScaled)?.size, CGSize(width: 32, height: 16))
        XCTAssertNotNil(cache.get(kRoute))

        // Invalidation on packageGeneration, theme, locale, or dpr clears all entries.
        cache.invalidateIfNeeded(generation: 11, theme: 0, locale: 0, dpr: 300)
        XCTAssertEqual(cache.count, 0)
        XCTAssertEqual(cache.totalBytes, 0)

        cache.set(kBase, image: small)
        cache.invalidateIfNeeded(generation: 11, theme: 1, locale: 0, dpr: 300)
        XCTAssertEqual(cache.count, 0)

        cache.set(kBase, image: small)
        cache.invalidateIfNeeded(generation: 11, theme: 1, locale: 2, dpr: 300)
        XCTAssertEqual(cache.count, 0)

        cache.set(kBase, image: small)
        cache.invalidateIfNeeded(generation: 11, theme: 1, locale: 2, dpr: 200)
        XCTAssertEqual(cache.count, 0)
    }

    func testByteCostFallbackWhenCGImageIsNil() {
        let ci = CIImage(color: CIColor.red).cropped(to: CGRect(x: 0, y: 0, width: 32, height: 16))
        let ciBacked = UIImage(ciImage: ci, scale: 2, orientation: .up)
        XCTAssertNil(ciBacked.cgImage)
        // CIImage extent is in pixels (32x16), so at @2x UIImage.size is 16x8 pt -> 32x16 px RGBA.
        let cost = LabelBitmapCache.byteCost(of: ciBacked)
        XCTAssertEqual(cost, 32 * 16 * 4)
    }

    func testStickyTierMaskingAndFlagDecoding() {
        let packedTier: UInt8 = 1 | (MapFrame.sideBottom << MapFrame.labelSideShift)
        let packedFlags: UInt8 = MapFrame.labelFloorTag
            | (MapFrame.degradeIcon << MapFrame.labelDegradeShift)
            | MapFrame.labelLeaving
            | MapFrame.labelRouteFloor
        let anchor = MapFrame.LabelAnchor(labelId: 42, tier: packedTier, flags: packedFlags, x: 10, y: 20)

        XCTAssertEqual(anchor.stickyTier, 1)
        XCTAssertEqual(anchor.stickySide, MapFrame.sideBottom)
        XCTAssertEqual(anchor.degradeLevel, MapFrame.degradeIcon)
        XCTAssertTrue(anchor.floorTag)
        XCTAssertTrue(anchor.leaving)
        XCTAssertTrue(anchor.routeFloor)
        XCTAssertFalse(anchor.selected)

        // MapFrame.partition masks markerClass with 0x3F so side bits never corrupt marker class.
        let markerRecord = MapFrame.LabelAnchor(
            labelId: 99,
            tier: MapFrame.markerResultPin | (MapFrame.sideLeft << MapFrame.labelSideShift),
            flags: MapFrame.labelMarker | MapFrame.labelSelected,
            x: 100,
            y: 200
        )
        let partitioned = MapFrame.partition([markerRecord, anchor])
        XCTAssertEqual(partitioned.markers.count, 1)
        XCTAssertEqual(partitioned.markers[0].markerClass, MapFrame.markerResultPin)
        XCTAssertTrue(partitioned.markers[0].selected)
        XCTAssertEqual(partitioned.labels.count, 1)
    }

    func testDotPaletteMapsTransitAndInformationWithoutEmergencyRed() {
        for cat in ["exit", "gate", "platform", "elevator", "escalator", "stairs", "ticketing", "bus", "taxi", "information"] {
            XCTAssertEqual(DotPalette.color(for: cat), DotPalette.transit, "category \(cat) should map to transit")
        }
        for cat in ["first_aid", "aed"] {
            XCTAssertEqual(DotPalette.color(for: cat), DotPalette.emergency, "category \(cat) should map to emergency")
        }
        XCTAssertEqual(DotPalette.color(for: "food"), DotPalette.retail)
        XCTAssertEqual(DotPalette.color(for: "restroom"), DotPalette.facility)
    }
}
