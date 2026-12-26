import CoreGraphics
import Foundation
import UIKit
import XCTest
@testable import StaNavi

@MainActor
final class BuildingLogosTests: XCTestCase {
    /// Synthesizes a minimal solid-colour PNG in memory (no real company logos committed).
    private func makeTestPngData(width: Int, height: Int) throws -> Data {
        let format = UIGraphicsImageRendererFormat()
        format.scale = 1
        format.opaque = false
        format.preferredRange = .standard
        let renderer = UIGraphicsImageRenderer(size: CGSize(width: width, height: height), format: format)
        let image = renderer.image { ctx in
            UIColor(red: 0.13, green: 0.4, blue: 0.67, alpha: 1.0).setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: width, height: height))
        }
        return try XCTUnwrap(image.pngData())
    }

    /// A PNG of seeded noise, so its pixel data barely compresses and fills a long `IDAT` chunk.
    private func makeNoisePngData(width: Int, height: Int) throws -> Data {
        var seed: UInt32 = 0x2545_F491
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        for i in bytes.indices {
            seed = seed &* 1_664_525 &+ 1_013_904_223
            bytes[i] = i % 4 == 3 ? 0xFF : UInt8(truncatingIfNeeded: seed >> 24)
        }
        let provider = try XCTUnwrap(CGDataProvider(data: Data(bytes) as CFData))
        let image = try XCTUnwrap(CGImage(
            width: width,
            height: height,
            bitsPerComponent: 8,
            bitsPerPixel: 32,
            bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: provider,
            decode: nil,
            shouldInterpolate: false,
            intent: .defaultIntent
        ))
        return try XCTUnwrap(UIImage(cgImage: image).pngData())
    }

    private func logoReply(_ data: Data) -> LabelLogoReply {
        LabelLogoReply(logo: LabelLogo(path: "logos/test.png", mime: "image/png", base64: data.base64EncodedString()))
    }

    /// The RGBA bytes of the centre pixel of `image`, read by drawing it into a 1×1 context.
    private func centrePixel(_ image: CGImage) throws -> [UInt8] {
        var pixel = [UInt8](repeating: 0, count: 4)
        let drawn = pixel.withUnsafeMutableBytes { buffer -> Bool in
            guard let context = CGContext(
                data: buffer.baseAddress,
                width: 1,
                height: 1,
                bitsPerComponent: 8,
                bytesPerRow: 4,
                space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            ) else { return false }
            context.draw(image, in: CGRect(x: -image.width / 2, y: -image.height / 2, width: image.width, height: image.height))
            return true
        }
        XCTAssertTrue(drawn)
        return pixel
    }

    func testLabelInfoAndCatalogDecodeLogoWhenPresentOrAbsent() throws {
        let json = """
        {
          "package_generation": 42,
          "labels": [
            {
              "label_id": 0,
              "kind": "building",
              "floor": 0,
              "tier": 3,
              "name": {"ja": "東タワー", "en": "East Tower"},
              "building_kind": "building",
              "logo": "logos/east_tower.png",
              "height_m": 45.0
            },
            {
              "label_id": 1,
              "kind": "building",
              "floor": 0,
              "tier": 3,
              "name": {"ja": "北別館", "en": "North Annex"},
              "logo": null
            },
            {
              "label_id": 2,
              "kind": "poi",
              "floor": 0,
              "tier": 1,
              "name": {"ja": "改札", "en": "Gate"},
              "category": "gate"
            }
          ]
        }
        """

        let catalog = try KnzJSON.decode(LabelCatalog.self, json)
        XCTAssertEqual(catalog.packageGeneration, 42)
        XCTAssertEqual(catalog.labels.count, 3)
        XCTAssertTrue(catalog.labels[0].isBuilding)
        XCTAssertEqual(catalog.labels[0].logo, "logos/east_tower.png")
        XCTAssertTrue(catalog.labels[1].isBuilding)
        XCTAssertNil(catalog.labels[1].logo)
        XCTAssertFalse(catalog.labels[2].isBuilding)
        XCTAssertNil(catalog.labels[2].logo)
    }

    func testSpriteSizeWithAndWithoutLogoAndRenderedBitmapWidth() throws {
        let haloPad: CGFloat = 3
        let textSize = CGSize(width: 50, height: 12)

        let withoutLogo = BuildingLogoLayout.spriteLayout(
            textSize: textSize,
            haloPad: haloPad,
            poiDot: false,
            hasLogo: false
        )
        let withLogo = BuildingLogoLayout.spriteLayout(
            textSize: textSize,
            haloPad: haloPad,
            poiDot: false,
            hasLogo: true
        )

        XCTAssertEqual(withoutLogo.size, CGSize(width: 56, height: 18))
        XCTAssertEqual(withoutLogo.lead, 0)

        let extraWidth = BuildingLogoLayout.logoPt + BuildingLogoLayout.logoGapPt
        XCTAssertEqual(withLogo.size.width, withoutLogo.size.width + extraWidth)
        XCTAssertEqual(withLogo.size.height, BuildingLogoLayout.logoPt + haloPad * 2)
        XCTAssertEqual(withLogo.lead, extraWidth)
        XCTAssertEqual(withLogo.logoBox, BuildingLogoLayout.logoPt)

        // End-to-end rasterization check: rendered sprite with PNG logo grows by 16 + 4 = 20 pt.
        let pngData = try makeTestPngData(width: 32, height: 16)
        let logoImage = try XCTUnwrap(UIImage(data: pngData))
        let anchor = MapFrame.LabelAnchor(labelId: 0, tier: 3, flags: 0, x: 100, y: 100)
        let info = LabelInfo(
            labelId: 0,
            kind: "building",
            tier: 3,
            name: L10n("東タワー", "East Tower"),
            logo: "logos/east_tower.png"
        )

        let nameOnly = MapOverlay.rasterizeLabel(
            label: anchor,
            info: info,
            name: "East Tower",
            lang: .en,
            degrade: MapFrame.degradeFull,
            scale: 1,
            displayScale: 2,
            logo: nil
        )
        let withPngLogo = MapOverlay.rasterizeLabel(
            label: anchor,
            info: info,
            name: "East Tower",
            lang: .en,
            degrade: MapFrame.degradeFull,
            scale: 1,
            displayScale: 2,
            logo: logoImage
        )

        XCTAssertEqual(withPngLogo.size.width, nameOnly.size.width + extraWidth, accuracy: 1.0)
        XCTAssertGreaterThanOrEqual(withPngLogo.size.height, BuildingLogoLayout.logoPt + haloPad * 2)
    }

    func testFitLogoBoxPreservesAspectRatioCenteredInsideSquare() {
        let square = BuildingLogoLayout.fitLogoBox(naturalWidth: 32, naturalHeight: 32, box: 16)
        XCTAssertEqual(square, BuildingLogoLayout.LogoBox(x: 0, y: 0, width: 16, height: 16))

        let wide = BuildingLogoLayout.fitLogoBox(naturalWidth: 64, naturalHeight: 32, box: 16)
        XCTAssertEqual(wide.x, 0, accuracy: 1e-5)
        XCTAssertEqual(wide.y, 4, accuracy: 1e-5)
        XCTAssertEqual(wide.width, 16, accuracy: 1e-5)
        XCTAssertEqual(wide.height, 8, accuracy: 1e-5)

        let tall = BuildingLogoLayout.fitLogoBox(naturalWidth: 20, naturalHeight: 40, box: 16)
        XCTAssertEqual(tall.x, 4, accuracy: 1e-5)
        XCTAssertEqual(tall.y, 0, accuracy: 1e-5)
        XCTAssertEqual(tall.width, 8, accuracy: 1e-5)
        XCTAssertEqual(tall.height, 16, accuracy: 1e-5)

        let degenerate = BuildingLogoLayout.fitLogoBox(naturalWidth: 0, naturalHeight: -4, box: 16)
        XCTAssertEqual(degenerate, BuildingLogoLayout.LogoBox(x: 0, y: 0, width: 16, height: 16))
    }

    func testCacheFetchesOncePerPackageDropsOnChangeAndFallsBackOnSvgOrBroken() throws {
        let pngData = try makeTestPngData(width: 24, height: 12)
        let pngB64 = pngData.base64EncodedString()
        let svgB64 = Data("<svg xmlns='http://www.w3.org/2000/svg'/>".utf8).base64EncodedString()

        let catalog = [
            LabelInfo(labelId: 0, kind: "building", logo: "logos/tower.png"),
            LabelInfo(labelId: 1, kind: "building", logo: "logos/tower.png"),
            LabelInfo(labelId: 2, kind: "building", logo: "logos/vector.svg"),
            LabelInfo(labelId: 3, kind: "building", logo: "logos/missing.png"),
            LabelInfo(labelId: 4, kind: "building", logo: "logos/corrupt.png"),
            LabelInfo(labelId: 5, kind: "building", logo: "logos/not_png.png"),
            LabelInfo(labelId: 6, kind: "building", logo: "logos/failed.png"),
            LabelInfo(labelId: 7, kind: "building", logo: nil),
            LabelInfo(labelId: 8, kind: "poi", logo: "logos/poi_ignored.png"),
        ]

        var calls: [Int] = []
        let fetch: (Int) -> String? = { id in
            calls.append(id)
            switch id {
            case 0, 1:
                return #"{"logo":{"path":"logos/tower.png","mime":"image/png","base64":"\#(pngB64)"}}"#
            case 2:
                return #"{"logo":{"path":"logos/vector.svg","mime":"image/svg+xml","base64":"\#(svgB64)"}}"#
            case 3:
                return #"{"logo":null}"#
            case 4:
                return #"{"logo":{"path":"logos/corrupt.png","mime":"image/png","base64":"!!!not-base64!!!"}}"#
            case 5:
                return #"{"logo":{"path":"logos/not_png.png","mime":"image/png","base64":"\#(svgB64)"}}"#
            case 6:
                return nil
            default:
                return #"{"logo":null}"#
            }
        }

        let cache = BuildingLogoCache()
        let loaded = cache.loadAll(generation: 1, catalog: catalog, fetch: fetch)

        XCTAssertEqual(Set(loaded.keys), ["logos/tower.png"])
        let towerImg = try XCTUnwrap(loaded["logos/tower.png"])
        XCTAssertEqual(towerImg.cgImage?.width, 24)
        XCTAssertEqual(towerImg.cgImage?.height, 12)
        // Duplicate path (1), nil logo (7), and non-building POI (8) are not fetched.
        XCTAssertEqual(calls, [0, 2, 3, 4, 5, 6])

        // Second call for the same package generation reuses cached results without re-fetching.
        calls.removeAll()
        let again = cache.loadAll(generation: 1, catalog: catalog, fetch: fetch)
        XCTAssertTrue(calls.isEmpty)
        XCTAssertEqual(Set(again.keys), ["logos/tower.png"])

        // Switching package generation drops previous logos cleanly.
        let nextLoaded = cache.loadAll(
            generation: 2,
            catalog: [LabelInfo(labelId: 0, kind: "building", logo: nil)],
            fetch: fetch
        )
        XCTAssertTrue(nextLoaded.isEmpty)
        XCTAssertTrue(cache.snapshot().isEmpty)

        XCTAssertNil(BuildingLogoDecoder.decodePng(reply: LabelLogoReply(logo: nil)))
        XCTAssertTrue(BuildingLogoDecoder.isPng(pngData))
        XCTAssertFalse(BuildingLogoDecoder.isPng(Data([0x00, 0x01, 0x02])))
    }

    func testLabelBitmapCacheRedrawsWhenLogoArrivesAfterNameWasCached() throws {
        let cache = LabelBitmapCache()
        cache.invalidateIfNeeded(generation: 5, theme: 0, locale: 0, dpr: 200)

        let pngData = try makeTestPngData(width: 16, height: 16)
        let logoImage = try XCTUnwrap(UIImage(data: pngData))
        let anchor = MapFrame.LabelAnchor(labelId: 12, tier: 3, flags: 0, x: 50, y: 50)
        let info = LabelInfo(labelId: 12, kind: "building", tier: 3, name: L10n("東タワー", "East Tower"), logo: "logos/east_tower.png")

        let keyWithoutLogo = LabelBitmapCache.Key(
            labelId: 12,
            degrade: MapFrame.degradeFull,
            routeFloor: false,
            selected: false,
            fontScale: 1.0,
            hasLogo: false
        )
        let keyWithLogo = LabelBitmapCache.Key(
            labelId: 12,
            degrade: MapFrame.degradeFull,
            routeFloor: false,
            selected: false,
            fontScale: 1.0,
            hasLogo: true
        )

        let nameOnly = MapOverlay.rasterizeLabel(
            label: anchor,
            info: info,
            name: "East Tower",
            lang: .en,
            degrade: MapFrame.degradeFull,
            scale: 1,
            displayScale: 2,
            logo: nil
        )
        cache.set(keyWithoutLogo, image: nameOnly)

        XCTAssertNotNil(cache.get(keyWithoutLogo))
        XCTAssertNil(cache.get(keyWithLogo), "arriving logo must miss the name-only cache entry so the label redraws")

        let withLogo = MapOverlay.rasterizeLabel(
            label: anchor,
            info: info,
            name: "East Tower",
            lang: .en,
            degrade: MapFrame.degradeFull,
            scale: 1,
            displayScale: 2,
            logo: logoImage
        )
        cache.set(keyWithLogo, image: withLogo)
        let cachedWithLogo = try XCTUnwrap(cache.get(keyWithLogo))
        XCTAssertGreaterThan(cachedWithLogo.size.width, nameOnly.size.width)
    }

    func testDecoderMakesBoundedThumbnailKeepingAspectWithoutUpscaling() throws {
        let cases: [(width: Int, height: Int, expected: (Int, Int))] = [
            (2048, 2048, (64, 64)),
            (1000, 250, (64, 16)),
            (120, 480, (16, 64)),
            (24, 12, (24, 12)),
        ]
        for c in cases {
            let png = try makeTestPngData(width: c.width, height: c.height)
            let image = try XCTUnwrap(BuildingLogoDecoder.decodePng(reply: logoReply(png)), "\(c.width)×\(c.height)")
            let cg = try XCTUnwrap(image.cgImage)
            XCTAssertEqual(cg.width, c.expected.0, "\(c.width)×\(c.height)")
            XCTAssertEqual(cg.height, c.expected.1, "\(c.width)×\(c.height)")
            XCTAssertEqual(image.scale, 1)
            XCTAssertEqual(image.size, CGSize(width: c.expected.0, height: c.expected.1))
        }

        let solidPng = try makeTestPngData(width: 300, height: 300)
        let solid = try XCTUnwrap(BuildingLogoDecoder.decodePng(reply: logoReply(solidPng))?.cgImage)
        let pixel = try centrePixel(solid)
        XCTAssertEqual(Double(pixel[0]), 0.13 * 255, accuracy: 3)
        XCTAssertEqual(Double(pixel[1]), 0.40 * 255, accuracy: 3)
        XCTAssertEqual(Double(pixel[2]), 0.67 * 255, accuracy: 3)
        XCTAssertEqual(pixel[3], 255)
    }

    func testDecoderFallsBackOnPngWithReadableHeaderButMissingPixels() throws {
        let png = try makeNoisePngData(width: 64, height: 64)
        XCTAssertNotNil(BuildingLogoDecoder.decodePng(reply: logoReply(png)))

        let idatType = Data("IDAT".utf8)
        let typeRange = try XCTUnwrap(png.range(of: idatType))
        let lengthBytes = png[(typeRange.lowerBound - 4)..<typeRange.lowerBound]
        let idatLength = lengthBytes.reduce(0) { $0 << 8 | Int($1) }
        XCTAssertGreaterThan(idatLength, 1024)

        let cutInsideIdat = png.prefix(typeRange.upperBound + idatLength / 2)
        XCTAssertNil(BuildingLogoDecoder.decodePng(reply: logoReply(Data(cutInsideIdat))))
        XCTAssertNil(BuildingLogoDecoder.decodePng(reply: logoReply(Data(png.dropLast(12)))))
        XCTAssertNil(BuildingLogoDecoder.decodePng(reply: logoReply(Data(png.prefix(33)))))
    }

    func testCacheReplacesLogoWhenPackageChangesPixelsAtSamePath() throws {
        let catalog = [LabelInfo(labelId: 0, kind: "building", logo: "logos/tower.png")]
        var png = try makeTestPngData(width: 40, height: 20)
        let fetch: (Int) -> String? = { _ in
            #"{"logo":{"path":"logos/tower.png","mime":"image/png","base64":"\#(png.base64EncodedString())"}}"#
        }
        let cache = BuildingLogoCache()

        let first = try XCTUnwrap(cache.loadAll(generation: 1, catalog: catalog, fetch: fetch)["logos/tower.png"])
        XCTAssertEqual(first.cgImage?.width, 40)

        png = try makeTestPngData(width: 10, height: 30)
        let second = try XCTUnwrap(cache.loadAll(generation: 2, catalog: catalog, fetch: fetch)["logos/tower.png"])
        XCTAssertEqual(second.cgImage?.width, 10)
        XCTAssertEqual(second.cgImage?.height, 30)
    }
}
