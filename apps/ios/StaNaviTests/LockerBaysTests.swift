import XCTest
@testable import StaNavi

final class LockerBaysTests: XCTestCase {
    private func locker(_ bays: String) throws -> Poi {
        try KnzJSON.decode(Poi.self, #"{"poi_id":"poi-lockers","category":"locker","locker_bays":\#(bays)}"#)
    }

    func testLockerBaysDecodeFromTheCorePoiJson() throws {
        let pois = try KnzJSON.decode([Poi].self, #"[{"poi_id":"poi-lockers","locker_bays":{"small":3,"medium":0,"large":1}},{"poi_id":"poi-atm","locker_bays":null}]"#)
        XCTAssertEqual(pois[0].lockerBays, LockerBays(small: 3, medium: 0, large: 1))
        XCTAssertEqual(pois[0].lockerBays?.total, 4)
        XCTAssertNil(pois[1].lockerBays)
    }

    func testReleaseBuildShowsBayCountsAndNeverAvailability() throws {
        let block = try XCTUnwrap(LockerBaysContent.block(for: try locker(#"{"small":3,"medium":0,"large":1}"#), isDebugBuild: false))
        XCTAssertEqual(block.rows.map(\.size), [.small, .large])
        XCTAssertEqual(block.rows.map(\.bays), [3, 1])
        XCTAssertEqual(block.total, 4)
        XCTAssertTrue(block.rows.allSatisfy { $0.demoAvailability == nil }, "release rows carry no availability")
    }

    func testDebugBuildSimulatesAvailabilityOnEveryRowDeterministically() throws {
        let poi = try locker(#"{"small":2,"medium":2,"large":2}"#)
        let block = try XCTUnwrap(LockerBaysContent.block(for: poi, isDebugBuild: true))
        XCTAssertEqual(block.rows.count, 3)
        // Tests build in Debug, where the generator is compiled in.
        XCTAssertTrue(block.rows.allSatisfy { $0.demoAvailability != nil }, "every debug row carries demo availability")
        XCTAssertEqual(block, LockerBaysContent.block(for: poi, isDebugBuild: true))
        XCTAssertEqual(block.rows.map(\.bays), LockerBaysContent.block(for: poi, isDebugBuild: false)?.rows.map(\.bays))
    }

    func testNoBaysNoBlock() throws {
        XCTAssertNil(LockerBaysContent.block(for: try locker("null"), isDebugBuild: true))
        XCTAssertNil(LockerBaysContent.block(for: try locker(#"{"small":0,"medium":0,"large":0}"#), isDebugBuild: false))
    }

    func testEveryLabelShipsFiveLanguages() {
        let labels = [LockerBaysContent.title, LockerBaysContent.demoData]
            + LockerBaySize.allCases.map(\.label) + DemoAvailability.allCases.map(\.label)
        for label in labels {
            for lang in Lang.allCases {
                XCTAssertFalse(label.get(lang).isEmpty, "\(label.en) for \(lang)")
            }
            XCTAssertNotNil(label.zhHant)
            XCTAssertNotNil(label.zhHans)
            XCTAssertNotNil(label.ko)
        }
        XCTAssertEqual(LockerBaysContent.totalBays(4, lang: .ja), "合計 4台")
        XCTAssertEqual(LockerBaysContent.bays(1, lang: .en), "1 bay")
        XCTAssertEqual(LockerBaysContent.totalBays(4, lang: .ko), "총 4대")
    }
}
