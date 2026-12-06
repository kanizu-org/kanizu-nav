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
        // A drag under way when the phone turns.
        XCTAssertNil(settle.offer(690, scale: 3, now: 1))
        XCTAssertNil(settle.offer(680, scale: 3, now: 1.01))
        XCTAssertEqual(settle.take(now: 1.01, force: true), 680)
        XCTAssertNil(settle.take(now: 1.01, force: true), "nothing more waits")
    }

    func testADetentSetInCodeGoesAtOnce() {
        // A phase change moves the sheet without a drag: one report, at its final value, passed on at once.
        var settle = SheetSettle()
        _ = settle.offer(694, scale: 3, now: 0)
        XCTAssertEqual(settle.offer(422, scale: 3, now: 10), 422)
        XCTAssertNil(settle.deadline)
        XCTAssertNil(settle.take(now: 10.3), "nothing waits")
        // The keyboard lifts it, then drops it back: each rest is framed at once.
        XCTAssertEqual(settle.offer(120, scale: 3, now: 20), 120)
        XCTAssertEqual(settle.offer(422, scale: 3, now: 30), 422)
    }

    func testTheStartOfADragStillWaits() {
        var settle = SheetSettle()
        _ = settle.offer(694, scale: 3, now: 0)
        // A finger starts with a small step after a quiet spell: a stream follows, held back until it rests.
        XCTAssertNil(settle.offer(690, scale: 3, now: 10))
        XCTAssertNil(settle.offer(600, scale: 3, now: 10.2), "a jump mid-stream is part of the drag")
        XCTAssertEqual(settle.take(now: 10.2 + SheetSettle.delay), 600)
        // A jump of no more than `jump` after a quiet spell is not taken for a detent set in code.
        XCTAssertNil(settle.offer(600 - SheetSettle.jump, scale: 3, now: 20))
        XCTAssertEqual(settle.take(now: 20 + SheetSettle.delay), 600 - SheetSettle.jump)
    }
}
