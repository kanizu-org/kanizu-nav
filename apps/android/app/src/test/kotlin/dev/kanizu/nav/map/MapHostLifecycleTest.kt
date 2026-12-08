package dev.kanizu.nav.map

import android.content.ComponentCallbacks2
import android.view.Surface
import dev.kanizu.nav.core.MapFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class MapHostLifecycleTest {

    @Test
    fun pausedStateBlocksRenderAttachAndRecoveryAndCancelsCallbacks() {
        val gate = SurfaceRenderGate()
        synchronized(gate.lock) {
            gate.onSurfaceAvailableLocked()
        }
        assertTrue(gate.canAttach())

        synchronized(gate.lock) {
            gate.onAttachedLocked()
        }
        assertTrue(gate.trySchedule())
        assertTrue(gate.isScheduled)

        var cancelCount = 0
        val sentinel = gate.beginPause(cancelScheduled = { cancelCount++ }) { "paused" }
        assertEquals("paused", sentinel)
        assertEquals(1, cancelCount)
        assertTrue(gate.isPaused)
        assertFalse(gate.isScheduled)

        // While paused, no new frame callbacks can be scheduled and drawFrame cannot render.
        assertFalse(gate.trySchedule())
        assertFalse(gate.tryScheduleDelayed())
        val canRenderWhilePaused = synchronized(gate.lock) { gate.consumeScheduledAndCanRenderLocked() }
        assertFalse(canRenderWhilePaused)

        // SURFACE_LOST during backgrounding marks detached and refuses immediate re-attach while paused.
        val canReattachWhilePaused = synchronized(gate.lock) { gate.onSurfaceLostLocked() }
        assertFalse(canReattachWhilePaused)
        assertFalse(gate.isAttached)
        assertFalse(gate.canAttach())

        // Resuming clears paused and requests deferred attach for the still-valid surface.
        val needsAttachOnResume = synchronized(gate.lock) { gate.onResumeLocked() }
        assertTrue(needsAttachOnResume)
        assertFalse(gate.isPaused)
        assertTrue(gate.canAttach())

        synchronized(gate.lock) {
            gate.onAttachedLocked()
        }
        assertTrue(gate.trySchedule())
        val canRenderAfterResume = synchronized(gate.lock) { gate.consumeScheduledAndCanRenderLocked() }
        assertTrue(canRenderAfterResume)
    }

    @Test
    fun surfaceDestroyedCancelsCallbacksBlocksFrameRateAndResetsCache() {
        val gate = SurfaceRenderGate()
        synchronized(gate.lock) {
            gate.onSurfaceAvailableLocked()
            gate.onAttachedLocked()
        }
        assertTrue(gate.tryScheduleDelayed())
        assertTrue(gate.isScheduled)

        val appliedSpecs = mutableListOf<FrameRateSpec>()
        val slowSpec = surfaceFrameRateSpec(MapFrame.PACING_SLOW, ThermalLadder.TIER_NOMINAL)
        assertTrue(gate.tryApplyFrameRate(slowSpec) { appliedSpecs.add(it); true })
        // Duplicate spec is deduplicated.
        assertFalse(gate.tryApplyFrameRate(slowSpec) { appliedSpecs.add(it); true })
        assertEquals(1, appliedSpecs.size)

        var cancelCount = 0
        gate.beginSurfaceDestroyed(cancelScheduled = { cancelCount++ }) {}
        assertEquals(1, cancelCount)
        assertFalse(gate.hasSurface)
        assertFalse(gate.isAttached)
        assertFalse(gate.isScheduled)
        assertEquals(-1f, gate.appliedFrameRate, 0f)
        assertEquals(-1, gate.appliedCompatibility)

        // Render and setFrameRate are both blocked after surfaceDestroyed.
        assertFalse(synchronized(gate.lock) { gate.consumeScheduledAndCanRenderLocked() })
        assertFalse(gate.tryScheduleDelayed())
        assertFalse(gate.tryApplyFrameRate(slowSpec) { appliedSpecs.add(it); true })
        assertEquals(1, appliedSpecs.size)

        // Once a fresh surface arrives, the cached frame-rate hint applies again cleanly.
        synchronized(gate.lock) {
            gate.onSurfaceAvailableLocked()
        }
        assertTrue(gate.tryApplyFrameRate(slowSpec) { appliedSpecs.add(it); true })
        assertEquals(2, appliedSpecs.size)
    }

    @Test
    fun surfaceFrameRateSpecCapsGesturesAt60HzAndUsesFixedSourceForCruise() {
        // PACING_SLOW (walking cruise): 30 / 20 / 15 / 15 Hz with FIXED_SOURCE.
        assertEquals(
            FrameRateSpec(30f, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE),
            surfaceFrameRateSpec(MapFrame.PACING_SLOW, ThermalLadder.TIER_NOMINAL),
        )
        assertEquals(
            FrameRateSpec(20f, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE),
            surfaceFrameRateSpec(MapFrame.PACING_SLOW, ThermalLadder.TIER_FAIR),
        )
        assertEquals(
            FrameRateSpec(15f, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE),
            surfaceFrameRateSpec(MapFrame.PACING_SLOW, ThermalLadder.TIER_SERIOUS),
        )
        assertEquals(
            FrameRateSpec(15f, Surface.FRAME_RATE_COMPATIBILITY_FIXED_SOURCE),
            surfaceFrameRateSpec(MapFrame.PACING_SLOW, ThermalLadder.TIER_CRITICAL),
        )

        // PACING_FULL (gestures/animations): capped at 60 Hz Nominal/Fair, 30 Hz Serious/Critical with DEFAULT.
        assertEquals(
            FrameRateSpec(60f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT),
            surfaceFrameRateSpec(MapFrame.PACING_FULL, ThermalLadder.TIER_NOMINAL),
        )
        assertEquals(
            FrameRateSpec(60f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT),
            surfaceFrameRateSpec(MapFrame.PACING_FULL, ThermalLadder.TIER_FAIR),
        )
        assertEquals(
            FrameRateSpec(30f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT),
            surfaceFrameRateSpec(MapFrame.PACING_FULL, ThermalLadder.TIER_SERIOUS),
        )
        assertEquals(
            FrameRateSpec(30f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT),
            surfaceFrameRateSpec(MapFrame.PACING_FULL, ThermalLadder.TIER_CRITICAL),
        )

        // PACING_IDLE releases frame-rate hint.
        assertEquals(
            FrameRateSpec(0f, Surface.FRAME_RATE_COMPATIBILITY_DEFAULT),
            surfaceFrameRateSpec(MapFrame.PACING_IDLE, ThermalLadder.TIER_NOMINAL),
        )

        // Choreographer slow-pacing fallback delays match 30 / 20 / 15 Hz targets.
        assertEquals(28L, slowFrameDelayMs(ThermalLadder.TIER_NOMINAL))
        assertEquals(45L, slowFrameDelayMs(ThermalLadder.TIER_FAIR))
        assertEquals(62L, slowFrameDelayMs(ThermalLadder.TIER_SERIOUS))
        assertEquals(62L, slowFrameDelayMs(ThermalLadder.TIER_CRITICAL))
    }

    @Suppress("DEPRECATION")
    @Test
    fun trimMemoryLevelForMapsAndroidCallbacksToBackgroundAndCritical() {
        assertEquals("critical", trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL))
        assertEquals("critical", trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_MODERATE))
        assertEquals("critical", trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_COMPLETE))
        assertEquals("background", trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN))
        assertEquals("background", trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_BACKGROUND))
        assertNull(trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_RUNNING_MODERATE))
        assertNull(trimMemoryLevelFor(ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW))
    }
}
