import XCTest
@testable import StaNavi

final class SheetSettleTests: XCTestCase {
    func testTheFirstEdgeGoesAtOnceRoundedToWholePixels() {
        var settle = SheetSettle()
        XCTAssertEqual(settle.offer(613.4, scale: 3, now: 0) ?? 0, 1840.0 / 3, accuracy: 1e-9)
        XCTAssertNil(settle.deadline)
    }

    func testADragFramesOnceWhenTheSheetRests() {
        var settle = SheetSettle()
        _ = settle.offer(700, scale: 3, now: 0)
        // A drag reports the edge every 1/120 s for half a second: nothing is passed on meanwhile.
        var passed: [Double] = []
        for frame in 1...60 {
            let now = Double(frame) / 120
            XCTAssertNil(settle.offer(700 - Double(frame) * 5, scale: 3, now: now))
            if let edge = settle.take(now: now) { passed.append(edge) }
        }
        XCTAssertEqual(passed, [])
        // It rests at 400: a quarter of a second later, once, the resting edge.
        XCTAssertNil(settle.take(now: 0.5 + SheetSettle.delay - 0.01))
        XCTAssertEqual(settle.take(now: 0.5 + SheetSettle.delay), 400)
        XCTAssertNil(settle.take(now: 2))
        XCTAssertNil(settle.deadline)
    }

    func testASpringSettlingByFractionsOfAPixelChangesNothing() {
        var settle = SheetSettle()
        _ = settle.offer(400, scale: 2, now: 0)
        XCTAssertNil(settle.offer(400.2, scale: 2, now: 0.1))
        XCTAssertNil(settle.deadline)
        // Dragged away and back to where it rests: nothing to frame again.
        XCTAssertNil(settle.offer(380, scale: 2, now: 0.2))
        XCTAssertNil(settle.offer(400, scale: 2, now: 0.3))
        XCTAssertNil(settle.take(now: 5))
    }

    func testANewSizeTakesTheEdgeAtOnce() {
        var settle = SheetSettle()
        _ = settle.offer(700, scale: 3, now: 0)
        XCTAssertNil(settle.offer(300, scale: 3, now: 1))
        XCTAssertEqual(settle.take(now: 1, force: true), 300)
        XCTAssertNil(settle.take(now: 1, force: true), "nothing more waits")
    }

    func testEachRestAfterTheFirstIsPassedOn() {
        // A phase change moves the sheet without a drag: one new edge, passed on once it holds.
        var settle = SheetSettle()
        _ = settle.offer(694, scale: 3, now: 0)
        XCTAssertNil(settle.offer(422, scale: 3, now: 10))
        XCTAssertEqual(settle.deadline ?? 0, 10 + SheetSettle.delay, accuracy: 1e-9)
        XCTAssertEqual(settle.take(now: 10.3), 422)
        // The keyboard lifts it, then drops it back: each rest is framed.
        XCTAssertNil(settle.offer(120, scale: 3, now: 20))
        XCTAssertEqual(settle.take(now: 20.3), 120)
        XCTAssertNil(settle.offer(422, scale: 3, now: 30))
        XCTAssertEqual(settle.take(now: 30.3), 422)
    }
}
