package dev.kanizu.nav.map

import android.os.PowerManager
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class GpuBackendPrefsTest {
    private class MemoryStore : GpuBackendPrefs.Store {
        val values = mutableMapOf<String, String>()
        override fun getString(key: String): String? = values[key]
        override fun putString(key: String, value: String) { values[key] = value }
        override fun remove(key: String) { values.remove(key) }
    }

    @Test
    fun attachFailureTripsStickyGlesKeyedToFingerprint() {
        val store = MemoryStore()
        val prefs = GpuBackendPrefs(store, fingerprint = "v1:fp-a")
        assertFalse(prefs.preferGles)

        // Non-GPU argument error does not trip fallback.
        assertFalse(prefs.recordAttachFailure("invalid_argument"))
        assertFalse(prefs.preferGles)

        // Vulkan device failure trips sticky GLES fallback and survives restart.
        assertTrue(prefs.recordAttachFailure("gpu_device_failed"))
        assertTrue(prefs.preferGles)
        assertTrue(GpuBackendPrefs(store, fingerprint = "v1:fp-a").preferGles)

        // An app/OS update with a new fingerprint automatically re-evaluates Vulkan.
        assertFalse(GpuBackendPrefs(store, fingerprint = "v2:fp-a").preferGles)

        // Debug reset clears sticky fallback.
        prefs.resetFallback()
        assertFalse(prefs.preferGles)
    }

    @Test
    fun transientAttachFailureRequiresTwoFailuresAndResetsOnPresented() {
        val store = MemoryStore()
        val prefs = GpuBackendPrefs(store, fingerprint = "v1:fp-transient")

        // A single transient window/validation/unavailable error stays on Vulkan.
        assertFalse(prefs.recordAttachFailure("surface_unusable"))
        assertFalse(prefs.preferGles)

        // A healthy presented frame resets the persisted failure counter.
        val afterRestartBeforePresent = GpuBackendPrefs(store, fingerprint = "v1:fp-transient")
        afterRestartBeforePresent.recordPresented()

        // After reset, another single transient failure still stays on Vulkan.
        assertFalse(afterRestartBeforePresent.recordAttachFailure("gpu_validation"))
        assertFalse(afterRestartBeforePresent.preferGles)

        // A second transient failure (even across restart) trips sticky GLES fallback.
        val nextLaunch = GpuBackendPrefs(store, fingerprint = "v1:fp-transient")
        assertTrue(nextLaunch.recordAttachFailure("gpu_unavailable"))
        assertTrue(nextLaunch.preferGles)
        assertTrue(GpuBackendPrefs(store, fingerprint = "v1:fp-transient").preferGles)

        // Already on GLES: further failures return false (no redundant retry).
        assertFalse(nextLaunch.recordAttachFailure("gpu_device_failed"))
    }

    @Test
    fun repeatedSurfaceLossWithinWindowTripsStickyGles() {
        val store = MemoryStore()
        val prefs = GpuBackendPrefs(store, fingerprint = "v1:fp-b", surfaceLostThreshold = 2, surfaceLostWindowMs = 5_000L)

        // Single loss followed by healthy presentation does not trip fallback.
        assertFalse(prefs.recordSurfaceLost(1_000L))
        prefs.recordPresented()
        assertFalse(prefs.recordSurfaceLost(2_000L))
        assertFalse(prefs.preferGles)

        // Second consecutive loss within window trips sticky GLES.
        assertTrue(prefs.recordSurfaceLost(4_000L))
        assertTrue(prefs.preferGles)
    }

    @Test
    fun thermalLadderMapsAndroidStatusesAndScaleCaps() {
        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_NONE))
        assertEquals(ThermalLadder.TIER_NOMINAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_LIGHT))
        assertEquals(ThermalLadder.TIER_FAIR, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_MODERATE))
        assertEquals(ThermalLadder.TIER_SERIOUS, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_SEVERE))
        assertEquals(ThermalLadder.TIER_CRITICAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_CRITICAL))
        assertEquals(ThermalLadder.TIER_CRITICAL, ThermalLadder.tierFromAndroidStatus(PowerManager.THERMAL_STATUS_EMERGENCY))

        assertEquals(2.0f, ThermalLadder.scaleCapForTier(0), 1e-6f)
        assertEquals(1.75f, ThermalLadder.scaleCapForTier(1), 1e-6f)
        assertEquals(1.5f, ThermalLadder.scaleCapForTier(2), 1e-6f)
        assertEquals(1.25f, ThermalLadder.scaleCapForTier(3), 1e-6f)
    }
}
