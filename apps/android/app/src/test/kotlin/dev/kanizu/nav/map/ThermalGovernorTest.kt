package dev.kanizu.nav.map

import android.os.PowerManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ThermalGovernorTest {

    @Test
    fun thermalLadderMapsLightToFairAndRejectsInvalidHeadroom() {
        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_NONE))
        assertEquals(ThermalLadder.TIER_FAIR, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_LIGHT))
        assertEquals(ThermalLadder.TIER_FAIR, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_MODERATE))
        assertEquals(ThermalLadder.TIER_SERIOUS, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_SEVERE))
        assertEquals(ThermalLadder.TIER_CRITICAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_CRITICAL))
        assertEquals(ThermalLadder.TIER_CRITICAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_EMERGENCY))
        assertEquals(ThermalLadder.TIER_CRITICAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_SHUTDOWN))
        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromAndroidStatus(-1))

        assertNull(ThermalLadder.tierFromHeadroom(Float.NaN))
        assertNull(ThermalLadder.tierFromHeadroom(Float.POSITIVE_INFINITY))
        assertNull(ThermalLadder.tierFromHeadroom(Float.NEGATIVE_INFINITY))
        assertNull(ThermalLadder.tierFromHeadroom(-1f))
        assertNull(ThermalLadder.tierFromHeadroom(-0.001f))

        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromHeadroom(0f))
        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromHeadroom(0.5f))
        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromHeadroom(0.849f))
        assertEquals(ThermalLadder.TIER_FAIR, ThermalLadder.tierFromHeadroom(0.85f))
        assertEquals(ThermalLadder.TIER_FAIR, ThermalLadder.tierFromHeadroom(0.949f))
        assertEquals(ThermalLadder.TIER_SERIOUS, ThermalLadder.tierFromHeadroom(0.95f))
        assertEquals(ThermalLadder.TIER_SERIOUS, ThermalLadder.tierFromHeadroom(1.2f))
    }

    @Test
    fun immediateDownshiftAndSixtySecondUpshiftHysteresis() {
        val gov = ThermalGovernor()
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.effectiveTier)
        assertNull(gov.remainingCooldownMs(0L))

        // Worsening via ADPF headroom transitions immediately even when status is NONE.
        assertEquals(ThermalLadder.TIER_FAIR, gov.updateHeadroom(0.87f, nowMs = 1_000L))
        assertEquals(0.87f, gov.lastHeadroom!!, 1e-6f)
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updateHeadroom(0.96f, nowMs = 2_000L))
        assertEquals(ThermalLadder.TIER_CRITICAL, gov.updateStatus(PowerManager.THERMAL_STATUS_CRITICAL, nowMs = 3_000L))
        assertNull(gov.remainingCooldownMs(3_000L))

        // Cooling begins at t = 10_000 ms (both status and headroom return to nominal).
        assertEquals(ThermalLadder.TIER_CRITICAL, gov.updateStatus(PowerManager.THERMAL_STATUS_NONE, nowMs = 10_000L))
        assertEquals(ThermalLadder.TIER_CRITICAL, gov.updateHeadroom(0.45f, nowMs = 10_000L))
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.rawTier)
        assertEquals(ThermalGovernor.UPSHIFT_COOLDOWN_MS, gov.remainingCooldownMs(10_000L))

        // 59.999 s later: still held at CRITICAL to prevent swapchain oscillation.
        assertEquals(ThermalLadder.TIER_CRITICAL, gov.tick(nowMs = 69_999L))
        assertEquals(1L, gov.remainingCooldownMs(69_999L))

        // Exactly 60.000 s of continuous cooling: steps down to NOMINAL and clears cooldown.
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.tick(nowMs = 70_000L))
        assertNull(gov.remainingCooldownMs(70_000L))
    }

    @Test
    fun heatSpikeDuringCooldownResetsHysteresisTimer() {
        val gov = ThermalGovernor()

        // Escalate immediately to SERIOUS.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updateStatus(PowerManager.THERMAL_STATUS_SEVERE, nowMs = 0L))

        // Start cooling at t = 1_000 ms.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updateStatus(PowerManager.THERMAL_STATUS_NONE, nowMs = 1_000L))
        assertEquals(30_000L, gov.remainingCooldownMs(31_000L))

        // Heat spikes back up to SERIOUS at t = 40_000 ms (via headroom >= 0.95): timer must reset.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updateHeadroom(0.98f, nowMs = 40_000L))
        assertNull(gov.remainingCooldownMs(40_000L))

        // Cooling restarts at t = 50_000 ms.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updateHeadroom(0.50f, nowMs = 50_000L))
        // At t = 90_000 ms (only 40 s after restart, though 89 s since first cooling): must still hold SERIOUS.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.tick(nowMs = 90_000L))
        assertEquals(20_000L, gov.remainingCooldownMs(90_000L))

        // At t = 110_000 ms (full 60 s since restart): steps down cleanly to NOMINAL.
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.tick(nowMs = 110_000L))
        assertNull(gov.remainingCooldownMs(110_000L))
    }

    @Test
    fun powerSaveModeEnforcesSeriousFloorAndObeysHysteresisOnRelease() {
        val gov = ThermalGovernor()

        // Battery Saver immediately lifts effective tier to SERIOUS even with nominal thermals.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updatePowerSaveMode(true, nowMs = 5_000L))
        assertTrue(gov.powerSaveMode)
        assertEquals(ThermalSnapshot(ThermalLadder.TIER_SERIOUS, null, true), gov.snapshot())

        // Worse thermal status (CRITICAL) still overrides the SERIOUS floor immediately.
        assertEquals(ThermalLadder.TIER_CRITICAL, gov.updateStatus(PowerManager.THERMAL_STATUS_CRITICAL, nowMs = 6_000L))

        // Status returns to NONE while powerSaveMode stays true: cools only down to SERIOUS after 60 s.
        assertEquals(ThermalLadder.TIER_CRITICAL, gov.updateStatus(PowerManager.THERMAL_STATUS_NONE, nowMs = 10_000L))
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.rawTier)
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.tick(nowMs = 70_000L))

        // Turning off powerSaveMode starts a fresh 60 s cooldown from SERIOUS to NOMINAL.
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.updatePowerSaveMode(false, nowMs = 80_000L))
        assertFalse(gov.powerSaveMode)
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.rawTier)
        assertEquals(ThermalLadder.TIER_SERIOUS, gov.tick(nowMs = 139_999L))
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.tick(nowMs = 140_000L))
    }

    @Test
    fun invalidHeadroomIsIgnoredWithoutCorruptingGovernorState() {
        val gov = ThermalGovernor()
        assertEquals(ThermalLadder.TIER_FAIR, gov.updateHeadroom(0.90f, nowMs = 1_000L))
        assertEquals(0.90f, gov.lastHeadroom!!, 1e-6f)

        // Rate-limited NaN clears lastHeadroom/headroomTier cleanly and starts cooling hysteresis.
        assertEquals(ThermalLadder.TIER_FAIR, gov.updateHeadroom(Float.NaN, nowMs = 2_000L))
        assertNull(gov.lastHeadroom)
        assertNull(gov.headroomTier)
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.rawTier)
        assertEquals(ThermalLadder.TIER_NOMINAL, gov.tick(nowMs = 62_000L))
    }
}
