import XCTest
@testable import StaNavi

final class ThermalGovernorTests: XCTestCase {

    func testFrameRateRangesCapGesturesAt60HzAndTightenCruise() {
        let fullNominal = ThermalTier.nominal.frameRateRange(for: .full)
        XCTAssertEqual(fullNominal.minimum, 30)
        XCTAssertEqual(fullNominal.maximum, 60)
        XCTAssertEqual(fullNominal.preferred, 60)

        let fullFair = ThermalTier.fair.frameRateRange(for: .full)
        XCTAssertEqual(fullFair.minimum, 30)
        XCTAssertEqual(fullFair.maximum, 60)
        XCTAssertEqual(fullFair.preferred, 60)

        let fullSerious = ThermalTier.serious.frameRateRange(for: .full)
        XCTAssertEqual(fullSerious.minimum, 20)
        XCTAssertEqual(fullSerious.maximum, 30)
        XCTAssertEqual(fullSerious.preferred, 30)

        let fullCritical = ThermalTier.critical.frameRateRange(for: .full)
        XCTAssertEqual(fullCritical.minimum, 15)
        XCTAssertEqual(fullCritical.maximum, 30)
        XCTAssertEqual(fullCritical.preferred, 20)

        let slowNominal = ThermalTier.nominal.frameRateRange(for: .slow)
        XCTAssertEqual(slowNominal.minimum, 15)
        XCTAssertEqual(slowNominal.maximum, 30)
        XCTAssertEqual(slowNominal.preferred, 30)

        let slowFair = ThermalTier.fair.frameRateRange(for: .slow)
        XCTAssertEqual(slowFair.minimum, 15)
        XCTAssertEqual(slowFair.maximum, 30)
        XCTAssertEqual(slowFair.preferred, 20)

        let slowSerious = ThermalTier.serious.frameRateRange(for: .slow)
        XCTAssertEqual(slowSerious.minimum, 15)
        XCTAssertEqual(slowSerious.maximum, 20)
        XCTAssertEqual(slowSerious.preferred, 15)

        let slowCritical = ThermalTier.critical.frameRateRange(for: .slow)
        XCTAssertEqual(slowCritical.minimum, 15)
        XCTAssertEqual(slowCritical.maximum, 20)
        XCTAssertEqual(slowCritical.preferred, 15)

        let idleSerious = ThermalTier.serious.frameRateRange(for: .idle)
        XCTAssertEqual(idleSerious.minimum, 15)
        XCTAssertEqual(idleSerious.maximum, 20)
        XCTAssertEqual(idleSerious.preferred, 15)
    }

    func testImmediateDownshiftAndSixtySecondUpshiftHysteresis() {
        var gov = ThermalGovernor()
        XCTAssertEqual(gov.effectiveTier, .nominal)
        XCTAssertNil(gov.remainingCooldown(now: 0))

        // Worsening transitions take effect immediately.
        XCTAssertEqual(gov.update(thermalStateTier: .fair, now: 1.0), .fair)
        XCTAssertEqual(gov.update(thermalStateTier: .serious, now: 2.0), .serious)
        XCTAssertEqual(gov.update(thermalStateTier: .critical, now: 3.0), .critical)
        XCTAssertNil(gov.remainingCooldown(now: 3.0))

        // Cooling to nominal begins cooldown timer at t = 10 s.
        XCTAssertEqual(gov.update(thermalStateTier: .nominal, now: 10.0), .critical)
        XCTAssertEqual(gov.rawTier, .nominal)
        XCTAssertEqual(gov.remainingCooldown(now: 10.0) ?? -1, 60.0, accuracy: 1e-6)

        // Held at critical just before 60 s elapse.
        XCTAssertEqual(gov.tick(now: 69.9), .critical)
        XCTAssertEqual(gov.remainingCooldown(now: 69.9) ?? -1, 0.1, accuracy: 1e-6)

        // Steps down once 60 s of continuous cooling have elapsed.
        XCTAssertEqual(gov.tick(now: 70.0), .nominal)
        XCTAssertNil(gov.remainingCooldown(now: 70.0))
    }

    func testHeatSpikeDuringCooldownResetsTimer() {
        var gov = ThermalGovernor()
        XCTAssertEqual(gov.update(thermalStateTier: .serious, now: 0.0), .serious)

        // Cooling starts at t = 1 s.
        XCTAssertEqual(gov.update(thermalStateTier: .nominal, now: 1.0), .serious)
        XCTAssertEqual(gov.remainingCooldown(now: 31.0) ?? -1, 30.0, accuracy: 1e-6)

        // Heat spikes back to serious at t = 40 s: pending cooldown resets.
        XCTAssertEqual(gov.update(thermalStateTier: .serious, now: 40.0), .serious)
        XCTAssertNil(gov.remainingCooldown(now: 40.0))

        // Cooling restarts at t = 50 s; at t = 90 s (40 s later) still held at serious.
        XCTAssertEqual(gov.update(thermalStateTier: .nominal, now: 50.0), .serious)
        XCTAssertEqual(gov.tick(now: 90.0), .serious)
        XCTAssertEqual(gov.remainingCooldown(now: 90.0) ?? -1, 20.0, accuracy: 1e-6)

        // At t = 110 s (full 60 s after restart), steps down to nominal.
        XCTAssertEqual(gov.tick(now: 110.0), .nominal)
        XCTAssertNil(gov.remainingCooldown(now: 110.0))
    }

    func testLowPowerModeEnforcesSeriousFloorAndObeysHysteresisOnRelease() {
        var gov = ThermalGovernor(initialState: .nominal, isLowPowerModeEnabled: true)
        XCTAssertEqual(gov.effectiveTier, .serious)
        XCTAssertEqual(gov.rawTier, .serious)
        XCTAssertTrue(gov.isLowPowerModeEnabled)

        // Critical thermal state still rises above the serious Low Power Mode floor.
        XCTAssertEqual(gov.update(thermalStateTier: .critical, now: 5.0), .critical)

        // When thermal state returns to nominal while Low Power Mode stays on, cooling stops at serious.
        XCTAssertEqual(gov.update(thermalStateTier: .nominal, now: 10.0), .critical)
        XCTAssertEqual(gov.rawTier, .serious)
        XCTAssertEqual(gov.tick(now: 70.0), .serious)

        // Turning Low Power Mode off requires a fresh 60 s cooldown before stepping down to nominal.
        XCTAssertEqual(gov.update(isLowPowerModeEnabled: false, now: 80.0), .serious)
        XCTAssertFalse(gov.isLowPowerModeEnabled)
        XCTAssertEqual(gov.rawTier, .nominal)
        XCTAssertEqual(gov.tick(now: 139.9), .serious)
        XCTAssertEqual(gov.tick(now: 140.0), .nominal)
    }
}
