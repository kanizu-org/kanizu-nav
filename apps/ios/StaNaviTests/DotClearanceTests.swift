import CoreGraphics
import XCTest
@testable import StaNavi

final class DotClearanceTests: XCTestCase {
    /// A 60 × 16 label: half-extents 30 × 8, the dot at the origin.
    private func near(_ cx: CGFloat, _ cy: CGFloat) -> Bool {
        boxNearPoint(center: CGPoint(x: cx, y: cy), halfWidth: 30, halfHeight: 8, point: .zero, radius: 15)
    }

    func testALabelOnTheDotOrWithinItsClearanceYields() {
        XCTAssertTrue(near(0, 0), "an entrance label where the traveller stands")
        XCTAssertTrue(near(25, 3), "text running across the dot")
        XCTAssertTrue(near(0, 22), "an edge 14 pt below the dot")
        XCTAssertTrue(near(44, 0), "an edge 14 pt to the side")
    }

    func testALabelClearOfTheDotStays() {
        XCTAssertFalse(near(0, 24), "an edge 16 pt below")
        XCTAssertFalse(near(46, 0), "an edge 16 pt to the side")
        // Both edges 11 pt off: inside the square round the dot, outside its circle (√242 ≈ 15.6 pt).
        XCTAssertFalse(near(41, 19), "a corner past the round clearance")
    }
}
