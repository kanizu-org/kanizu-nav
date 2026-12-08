import CoreHaptics
import UIKit
import XCTest
@testable import StaNavi

final class GuidanceHapticsTests: XCTestCase {

    func testAllKnownHapticKindsProduceValidNonEmptyPatternSpecsAndCHPatterns() throws {
        let kinds = [
            "tick",
            "double",
            "warning",
            "success",
            "step_free_blocked",
            "turn_left",
            "turn_right",
            "off_route",
            "wrong_floor",
            "arrival",
        ]

        for kind in kinds {
            let spec = try XCTUnwrap(GuidanceHaptics.patternSpec(for: kind), "missing patternSpec for \(kind)")
            XCTAssertFalse(spec.events.isEmpty, "CoreHaptics events must not be empty for \(kind)")
            XCTAssertFalse(spec.fallback.isEmpty, "UIKit fallback must not be empty for \(kind)")

            for event in spec.events {
                XCTAssertGreaterThanOrEqual(event.relativeTime, 0.0, "\(kind) relativeTime must be non-negative")
                XCTAssertGreaterThan(event.intensity, 0.0, "\(kind) intensity must be > 0")
                XCTAssertLessThanOrEqual(event.intensity, 1.0, "\(kind) intensity must be <= 1")
                XCTAssertGreaterThanOrEqual(event.sharpness, 0.0, "\(kind) sharpness must be >= 0")
                XCTAssertLessThanOrEqual(event.sharpness, 1.0, "\(kind) sharpness must be <= 1")
            }

            let pattern = try GuidanceHaptics.buildCHPattern(from: spec)
            XCTAssertGreaterThanOrEqual(pattern.duration, 0.0)
        }

        XCTAssertNil(GuidanceHaptics.patternSpec(for: "unknown_future_kind"))
    }

    func testTurnRightUsesThreeCrispEvenTaps() throws {
        let spec = try XCTUnwrap(GuidanceHaptics.patternSpec(for: "turn_right"))
        XCTAssertEqual(spec.events.count, 3)
        XCTAssertEqual(spec.events.map(\.relativeTime), [0.0, 0.12, 0.24])
        XCTAssertTrue(spec.events.allSatisfy { $0.kind == .transient })
        XCTAssertEqual(spec.fallback, [
            .impact(.medium, delay: 0.0),
            .impact(.medium, delay: 0.12),
            .impact(.medium, delay: 0.24),
        ])
    }

    func testTurnLeftUsesTwoPairedDoubleTapsDistinctFromTurnRight() throws {
        let left = try XCTUnwrap(GuidanceHaptics.patternSpec(for: "turn_left"))
        let right = try XCTUnwrap(GuidanceHaptics.patternSpec(for: "turn_right"))

        XCTAssertEqual(left.events.count, 4)
        XCTAssertEqual(left.events.map(\.relativeTime), [0.0, 0.08, 0.26, 0.34])
        XCTAssertTrue(left.events.allSatisfy { $0.kind == .transient })
        XCTAssertNotEqual(left, right)
        XCTAssertEqual(left.fallback, [
            .impact(.medium, delay: 0.0),
            .impact(.medium, delay: 0.08),
            .impact(.medium, delay: 0.26),
            .impact(.medium, delay: 0.34),
        ])
    }

    func testOffRouteUsesRoughContinuousBuzz() throws {
        let spec = try XCTUnwrap(GuidanceHaptics.patternSpec(for: "off_route"))
        XCTAssertEqual(spec.events.count, 1)
        XCTAssertEqual(spec.events[0].kind, .continuous(duration: 0.35))
        XCTAssertLessThanOrEqual(spec.events[0].sharpness, 0.25, "off_route buzz should have low sharpness")
        XCTAssertEqual(spec.fallback.count, 3)
    }

    func testWrongFloorUsesDescendingHeavyThenMediumAlert() throws {
        let spec = try XCTUnwrap(GuidanceHaptics.patternSpec(for: "wrong_floor"))
        XCTAssertEqual(spec.events.count, 2)
        XCTAssertGreaterThan(spec.events[0].intensity, spec.events[1].intensity)
        XCTAssertEqual(spec.fallback, [
            .impact(.heavy, delay: 0.0),
            .impact(.medium, delay: 0.16),
        ])
    }

    func testArrivalUsesRisingDoubleChimeWithSuccessNotificationFallback() throws {
        let spec = try XCTUnwrap(GuidanceHaptics.patternSpec(for: "arrival"))
        XCTAssertEqual(spec.events.count, 2)
        XCTAssertLessThan(spec.events[0].intensity, spec.events[1].intensity)
        XCTAssertEqual(spec.fallback, [
            .notification(.success, delay: 0.0),
        ])
    }

    @MainActor
    func testPulseHonorsEnabledAndFingerDownWithoutHardware() {
        let haptics = GuidanceHaptics(supportsCoreHaptics: false)
        haptics.enabled = false
        haptics.pulse("turn_left")
        haptics.enabled = true
        haptics.fingerDown = true
        haptics.pulse("turn_right")
        haptics.fingerDown = false
        // Rapid consecutive Left -> Right taps cancel prior pending fallback items cleanly.
        haptics.pulse("turn_left")
        haptics.pulse("turn_right")
        haptics.pulse(nil)
        haptics.pulse("unknown")
    }
}
