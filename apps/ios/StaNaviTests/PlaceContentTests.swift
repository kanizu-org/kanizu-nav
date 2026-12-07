import CoreGraphics
import ImageIO
import XCTest
@testable import StaNavi

/// Sideloaded place content: the hero-photo LRU, which sections a place gets, where sidecars
/// are found, and the controller's load / filter / clear flow against a fake session.
final class PlaceContentTests: XCTestCase {
    private var session: FakeSession!
    private var controller: StationController!

    override func setUpWithError() throws {
        session = FakeSession()
        controller = StationController(session: session)
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )
    }

    // MARK: Hero photo cache

    @MainActor
    func testHeroCacheEvictsLeastRecentlyUsedWithinSixMiB() {
        let cache = HeroPhotoCache()
        XCTAssertEqual(cache.budget, 6 * 1024 * 1024)
        // An 800×450 RGBA thumbnail: 1,440,000 B, so four fit and a fifth evicts one.
        let each = 800 * 450 * 4
        for key in ["1/a", "1/b", "1/c", "1/d"] { cache.put(key, HeroPhotoCache.Photo(image: nil, bytes: each)) }
        XCTAssertEqual(cache.totalBytes, 4 * each)
        XCTAssertNotNil(cache.get("1/a")) // touched: "1/b" is now the oldest
        cache.put("1/e", HeroPhotoCache.Photo(image: nil, bytes: each))
        XCTAssertLessThanOrEqual(cache.totalBytes, HeroPhotoDecoding.maxBytes)
        XCTAssertNil(cache.peek("1/b"))
        XCTAssertNotNil(cache.peek("1/a"))
        XCTAssertNotNil(cache.peek("1/e"))

        // Replacing an entry re-counts it rather than adding to it.
        cache.put("1/e", HeroPhotoCache.Photo(image: nil, bytes: 10))
        XCTAssertEqual(cache.totalBytes, 3 * each + 10)

        cache.clear()
        XCTAssertEqual(cache.count, 0)
        XCTAssertEqual(cache.totalBytes, 0)
    }

    func testHeroPhotosDecodeAsThumbnailsWithin800By450() throws {
        XCTAssertEqual(HeroPhotoDecoding.fitWithin(4000, 3000).width, 600)
        XCTAssertEqual(HeroPhotoDecoding.fitWithin(4000, 3000).height, 450)
        XCTAssertEqual(HeroPhotoDecoding.fitWithin(1600, 900).width, 800)
        XCTAssertEqual(HeroPhotoDecoding.fitWithin(320, 200).width, 320)
        XCTAssertNil(HeroPhotoDecoding.decode(Data()))
        XCTAssertNil(HeroPhotoDecoding.decode(Data([1, 2, 3])))

        // A 1600×900 PNG made here decodes to an 800×450 thumbnail.
        let context = try XCTUnwrap(CGContext(data: nil, width: 1600, height: 900, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.setFillColor(CGColor(red: 0, green: 0.4, blue: 0.4, alpha: 1))
        context.fill(CGRect(x: 0, y: 0, width: 1600, height: 900))
        let image = try XCTUnwrap(context.makeImage())
        let png = NSMutableData()
        let destination = try XCTUnwrap(CGImageDestinationCreateWithData(png as CFMutableData, "public.png" as CFString, 1, nil))
        CGImageDestinationAddImage(destination, image, nil)
        XCTAssertTrue(CGImageDestinationFinalize(destination))
        let thumbnail = try XCTUnwrap(HeroPhotoDecoding.decode(png as Data))
        XCTAssertEqual(thumbnail.width, 800)
        XCTAssertEqual(thumbnail.height, 450)
    }

    // MARK: Conditional rendering

    func testSectionsRenderStrictlyOnData() {
        XCTAssertEqual(StoreSections.of(nil), StoreSections())
        XCTAssertFalse(StoreSections.of(ContentRecord(poiId: "p")).any)
        XCTAssertEqual(StoreSections.of(ContentRecord(poiId: "p", hours: "07:00-21:00")), StoreSections(hours: true))
        // Unknown badges are not badges, and a plain-http link is not shown.
        XCTAssertEqual(StoreSections.of(ContentRecord(poiId: "p", url: "http://example.invalid", badges: ["parking"])), StoreSections())
        let full = ContentRecord(poiId: "p", summary: "s", description: "d", hours: "h", heroImage: "images/p.jpg", phone: "000", url: "https://example.invalid", badges: ["power", "wifi"])
        XCTAssertEqual(StoreSections.of(full), StoreSections(hero: true, summary: true, description: true, hours: true, badges: true, contact: true))
        XCTAssertEqual(full.contentBadges, [.wifi, .power])
        for badge in ContentBadge.allCases {
            for lang in Lang.allCases { XCTAssertFalse(badge.label.get(lang).isBlank) }
        }
    }

    func testMalformedContactNeverRenders() {
        let badURLs: [String?] = ["https://", "https:// spaced", "http://example.com", "javascript:alert(1)", "example.com", "", nil]
        for bad in badURLs {
            let record = ContentRecord(poiId: "p", url: bad)
            XCTAssertNil(record.safeURL, String(describing: bad))
            XCTAssertFalse(StoreSections.of(record).contact, String(describing: bad))
        }
        XCTAssertEqual(ContentRecord(poiId: "p", url: " https://example.com/menu ").safeURL?.host, "example.com")
        let badPhones: [String?] = ["", "  ", "---", "+", "(tel)", nil]
        for bad in badPhones {
            let record = ContentRecord(poiId: "p", phone: bad)
            XCTAssertNil(record.dialablePhone, String(describing: bad))
            XCTAssertFalse(StoreSections.of(record).contact, String(describing: bad))
        }
        XCTAssertEqual(ContentRecord(poiId: "p", phone: "+81 (3) 1234-5678").dialablePhone, "+81312345678")
    }

    func testLoadedCountIsSingularForOne() {
        XCTAssertEqual(PlaceContentStrings.loaded(1).get(.en), "1 place with rich content")
        XCTAssertEqual(PlaceContentStrings.loaded(3).get(.en), "3 places with rich content")
        XCTAssertEqual(PlaceContentStrings.loaded(1).get(.ja), "1件の店舗情報を読み込みました")
    }

    func testResultCardsGetAContentLineOnlyFromData() {
        XCTAssertNil(StoreSections.line(nil, .en))
        XCTAssertNil(StoreSections.line(ContentRecord(poiId: "p"), .en))
        XCTAssertEqual(StoreSections.line(ContentRecord(poiId: "p", summary: "Coffee"), .en), "Coffee")
        let many = ContentRecord(poiId: "p", summary: "Coffee", badges: ["stroller", "wifi", "power", "tax_free"])
        XCTAssertEqual(StoreSections.line(many, .en), "Coffee · Wi-Fi · Tax-free · Power outlets")
    }

    func testSummaryDecodesFromTheCoreShapeAndJoinsByPoiId() throws {
        let json = #"{"loaded":true,"matched":2,"unmatched":1,"rejected_images":3,"records":[{"poi_id":"a","summary":"x","badges":["wifi"],"future":1},{"poi_id":"b","badges":["tax_free","wifi"]}]}"#
        let summary = try KnzJSON.decode(ContentSummary.self, json)
        XCTAssertEqual(summary.rejectedImages, 3)
        let content = PlaceContent.of(summary)
        XCTAssertTrue(content.loaded)
        XCTAssertEqual(content.badges, [.wifi, .taxFree])
        XCTAssertTrue(content.has("b", .taxFree))
        XCTAssertFalse(content.has("a", .taxFree))
        XCTAssertNil(content["c"])
        // Each load gets its own photo keys.
        XCTAssertNotEqual(content.heroKey("a"), PlaceContent.of(summary).heroKey("a"))
    }

    func testSidecarsAreFoundImportedFirstThenInDocuments() throws {
        let fileManager = FileManager.default
        let root = fileManager.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? fileManager.removeItem(at: root) }
        let imported = root.appendingPathComponent("support/sidecars", isDirectory: true)
        let documents = root.appendingPathComponent("documents", isDirectory: true)
        try fileManager.createDirectory(at: imported, withIntermediateDirectories: true)
        try fileManager.createDirectory(at: documents, withIntermediateDirectories: true)
        let dirs: [URL?] = [imported, nil, documents]
        XCTAssertNil(Sidecars.find("demo", in: dirs))
        try Data([1]).write(to: documents.appendingPathComponent("demo.sidecar.zip"))
        XCTAssertEqual(Sidecars.find("demo", in: dirs)?.lastPathComponent, "demo.sidecar.zip")
        XCTAssertEqual(Sidecars.find("demo", in: dirs)?.deletingLastPathComponent().lastPathComponent, "documents")
        try Data([1]).write(to: Sidecars.imported(root.appendingPathComponent("support"), "demo"))
        XCTAssertEqual(Sidecars.find("demo", in: dirs)?.deletingLastPathComponent().lastPathComponent, "sidecars")
        XCTAssertNil(Sidecars.find("other", in: dirs))
        try Data().write(to: imported.appendingPathComponent("empty.sidecar.zip"))
        XCTAssertNil(Sidecars.find("empty", in: [imported]))
    }

    // MARK: Controller

    func testLoadingASidecarLightsBadgesAndPhotosAndABadOneKeepsIt() {
        XCTAssertFalse(controller.state.placeContent.loaded)
        XCTAssertNil(controller.contentImage("poi-cafe", of: controller.state.placeContent))

        XCTAssertTrue(controller.loadSidecar(path: "/sidecars/demo.sidecar.zip"))
        let content = controller.state.placeContent
        XCTAssertEqual(content["poi-cafe"]?.summary, "House-roasted coffee")
        XCTAssertEqual(content.badges, [.wifi, .power])
        XCTAssertEqual(session.last("content.load_sidecar")?["lang"] as? String, "en")
        XCTAssertEqual(controller.contentImage("poi-cafe", of: content), Data([1, 2, 3]))
        XCTAssertNil(controller.contentImage("poi-exit", of: content))
        XCTAssertEqual(controller.state.toast?.text, PlaceContentStrings.loaded(1))

        // A broken sidecar fails cleanly: the loaded one stays.
        XCTAssertFalse(controller.loadSidecar(path: brokenSidecarPath))
        XCTAssertEqual(controller.state.toast?.text, PlaceContentStrings.failed)
        XCTAssertEqual(controller.state.placeContent, content)

        // Text follows the language; the photo keys do not change.
        controller.setLang(.ja)
        XCTAssertEqual(controller.state.placeContent["poi-cafe"]?.summary, "自家焙煎のコーヒー")
        XCTAssertEqual(controller.state.placeContent.token, content.token)

        controller.clearSidecar()
        XCTAssertFalse(controller.state.placeContent.loaded)
        XCTAssertNotEqual(controller.state.placeContent.token, content.token)
        XCTAssertNil(controller.contentImage("poi-cafe", of: content))
    }

    func testBadgeFilterKeepsOnlyPlacesCarryingTheBadge() throws {
        session.searchHitsJSON = #"{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f"},{"poi_id":"poi-exit","name":{"ja":"南口","en":"South Exit"},"category":"exit","level_id":"level-1f"}]}"#
        controller.loadSidecar(path: "/sidecars/demo.sidecar.zip", announce: false)
        controller.openCategory(try XCTUnwrap(controller.state.categories.first { $0.id == "cafe" }))
        func results() -> ResultSetState { controller.state.phase.results! }
        XCTAssertEqual(results().results.count, 2)

        var filter = results().filter
        filter.badge = .wifi
        controller.setResultFilter(filter)
        XCTAssertEqual(results().results.map(\.poiId), ["poi-cafe"])
        XCTAssertTrue(results().filter.isActive)
        // The filter runs on the hits, so the core is asked for every match, not the first 200.
        let search = session.calls.last { $0.method == "search.query" }
        XCTAssertEqual(search?.payload?["limit"] as? Int, PlaceContent.badgeSearchLimit)

        filter.badge = .taxFree
        controller.setResultFilter(filter)
        XCTAssertTrue(results().results.isEmpty)

        // Removing the sidecar drops a filter it no longer backs.
        filter.badge = .wifi
        controller.setResultFilter(filter)
        controller.clearSidecar()
        XCTAssertNil(results().filter.badge)
        XCTAssertEqual(results().results.count, 2)
    }
}
