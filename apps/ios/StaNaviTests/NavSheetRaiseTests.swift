import XCTest
@testable import StaNavi

final class NavSheetRaiseTests: XCTestCase {
    func testPlainGuidanceKeepsTheCollapsedSheet() {
        XCTAssertNil(StationSheet.navRaiseReason(arrived: false, promptKind: nil))
        XCTAssertNil(StationSheet.navRaiseReason(arrived: false, promptKind: ""))
    }

    func testUrgentPromptsRaiseTheSheet() {
        for kind in ["wrong_floor", "reroute_offer", "step_free_blocked"] {
            XCTAssertEqual(StationSheet.navRaiseReason(arrived: false, promptKind: kind), kind)
        }
    }

    func testArrivalRaisesTheSheetAndOutranksAPrompt() {
        XCTAssertEqual(StationSheet.navRaiseReason(arrived: true, promptKind: nil), "arrived")
        XCTAssertEqual(StationSheet.navRaiseReason(arrived: true, promptKind: "reroute_offer"), "arrived")
    }
}
