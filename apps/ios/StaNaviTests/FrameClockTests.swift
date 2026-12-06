import XCTest
@testable import StaNavi

final class WalkPacerTests: XCTestCase {
    /// Feeds `frames` frame intervals; returns every step the walk takes (zeros for frames it skips).
    private func run(_ pacer: inout WalkPacer, _ frames: [Double]) -> [Double] {
        frames.map { pacer.step(elapsedS: $0) }
    }

    func testOneStepAFrameAtSixtyAndEveryOtherFrameAtOneTwenty() {
        var pacer = WalkPacer()
        let sixty = run(&pacer, Array(repeating: 1.0 / 60, count: 120))
        XCTAssertTrue(sixty.allSatisfy { abs($0 - 1.0 / 60) < 1e-12 }, "\(sixty)")
        var fast = WalkPacer()
        let oneTwenty = run(&fast, Array(repeating: 1.0 / 120, count: 240))
        for (i, step) in oneTwenty.enumerated() {
            XCTAssertEqual(step, i % 2 == 0 ? 0 : 1.0 / 60, accuracy: 1e-12, "frame \(i)")
        }
        // Real time, all of it.
        XCTAssertEqual(oneTwenty.reduce(0, +), 2.0, accuracy: 1e-9)
    }

    func testAStallIsPaidBackOverTheNextFramesWithoutAJump() {
        var pacer = WalkPacer()
        _ = run(&pacer, Array(repeating: 1.0 / 120, count: 60))
        // The main thread stalls for 0.3 s, then frames come every 1/120 s again.
        let after = run(&pacer, [0.3] + Array(repeating: 1.0 / 120, count: 120))
        let largest = after.max() ?? 0
        XCTAssertLessThanOrEqual(largest, WalkPacer.longestFrameS * (1 + WalkPacer.catchUp) + 1e-12, "a step of \(largest) s")
        // Within about two stall lengths the walk is back on real time.
        XCTAssertEqual(after.reduce(0, +), 0.3 + 120.0 / 120, accuracy: WalkPacer.minStepS)
        XCTAssertLessThan(pacer.owedS, WalkPacer.minStepS)
        // While catching up it moves at most half again its pace: over any two frames, no surge either.
        let pairs = zip(after.dropFirst(), after.dropFirst(2)).map { $0 + $1 }
        XCTAssertTrue(pairs.allSatisfy { $0 <= 2.0 / 120 * (1 + WalkPacer.catchUp) + 1e-12 }, "\(pairs)")
    }

    func testTheWalkKeepsRealTimeAtEveryRefreshRate() {
        for hz in [60.0, 90.0, 120.0, 144.0] {
            var pacer = WalkPacer()
            let steps = run(&pacer, Array(repeating: 1 / hz, count: Int(hz * 10)))
            XCTAssertEqual(steps.reduce(0, +) / 10, 1, accuracy: WalkPacer.minStepS / 10, "\(hz) Hz")
            XCTAssertTrue(steps.allSatisfy { $0 <= 2 / hz + 1e-12 }, "\(hz) Hz: no step of more than two frames")
        }
    }

    func testJitterAtSixtyHertzNeverSkipsAFrame() {
        var pacer = WalkPacer()
        // Frames half a millisecond early and late about 1/60 s.
        let frames = (0..<600).map { 1.0 / 60 + [-0.0005, 0.0005, -0.0004, 0.0003, 0.0005, -0.0005][$0 % 6] }
        let steps = run(&pacer, frames)
        XCTAssertEqual(steps.filter { $0 == 0 }.count, 0, "\(steps.prefix(12))")
        XCTAssertEqual(steps.reduce(0, +), frames.reduce(0, +), accuracy: WalkPacer.minStepS)
    }

    func testALongAbsenceIsForgottenAndBrokenFramesMoveNothing() {
        var pacer = WalkPacer()
        XCTAssertEqual(pacer.step(elapsedS: .nan), 0)
        XCTAssertEqual(pacer.step(elapsedS: -1), 0)
        XCTAssertEqual(pacer.step(elapsedS: .infinity), 0)
        _ = pacer.step(elapsedS: 30)
        XCTAssertLessThanOrEqual(pacer.owedS, WalkPacer.maxOwedS)
    }
}

final class LabelFaderTests: XCTestCase {
    private func label(_ id: Int, x: CGFloat = 10) -> MapFrame.LabelAnchor {
        MapFrame.LabelAnchor(labelId: id, tier: 0, flags: 0, x: x, y: 20)
    }

    func testALabelFadesInAndOutWhereItWasInsteadOfPopping() {
        var fader = LabelFader()
        let dt = 1.0 / 60
        var out = fader.update([label(1)], dt: dt)
        XCTAssertEqual(out.map(\.labelId), [1])
        XCTAssertGreaterThan(out[0].alpha, 0)
        XCTAssertLessThan(out[0].alpha, 0.2)
        XCTAssertTrue(fader.isFading)
        for _ in 0..<12 { out = fader.update([label(1, x: 30)], dt: dt) }
        XCTAssertEqual(out[0].alpha, 1)
        XCTAssertEqual(out[0].x, 30)
        XCTAssertFalse(fader.isFading)
        // It goes: it stays, under what is on show, where it last was, and fades out.
        out = fader.update([label(2)], dt: dt)
        XCTAssertEqual(out.map(\.labelId), [2, 1])
        XCTAssertEqual(out[1].x, 30)
        XCTAssertLessThan(out[1].alpha, 1)
        for _ in 0..<12 { out = fader.update([label(2)], dt: dt) }
        XCTAssertEqual(out.map(\.labelId), [2])
        // Back before it has gone: it fades in again from where it had got to.
        _ = fader.update([], dt: dt)
        out = fader.update([label(2)], dt: dt)
        XCTAssertEqual(out.count, 1)
        XCTAssertEqual(out[0].alpha, 1, accuracy: 1e-9)
    }

    func testAResetForgetsEveryLabel() {
        var fader = LabelFader()
        _ = fader.update([label(1)], dt: 1)
        fader.reset()
        XCTAssertEqual(fader.update([], dt: 1.0 / 60).count, 0)
        XCTAssertFalse(fader.isFading)
    }
}
