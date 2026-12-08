package dev.kanizu.nav.guidance

import android.os.VibrationAttributes
import android.os.VibrationEffect
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GuidanceHapticsTest {

    @Test
    fun tick_double_and_success_use_predefined_oem_effects() {
        for (hasAmp in listOf(true, false)) {
            assertEquals(
                HapticPlan.Predefined(VibrationEffect.EFFECT_TICK),
                GuidanceHaptics.planEffect("tick", hasAmplitudeControl = hasAmp),
            )
            assertEquals(
                HapticPlan.Predefined(VibrationEffect.EFFECT_DOUBLE_CLICK),
                GuidanceHaptics.planEffect("double", hasAmplitudeControl = hasAmp),
            )
            assertEquals(
                HapticPlan.Predefined(VibrationEffect.EFFECT_HEAVY_CLICK),
                GuidanceHaptics.planEffect("success", hasAmplitudeControl = hasAmp),
            )
        }
    }

    @Test
    fun warning_and_step_free_blocked_adapt_to_amplitude_control_capability() {
        val warnAmp = GuidanceHaptics.planEffect("warning", hasAmplitudeControl = true)
        assertTrue(warnAmp is HapticPlan.AmplitudeWaveform)

        val warnErm = GuidanceHaptics.planEffect("warning", hasAmplitudeControl = false)
        assertTrue("budget ERM motor must use timing-only waveform", warnErm is HapticPlan.TimingWaveform)
        assertAllActivePulsesAtLeast50Ms((warnErm as HapticPlan.TimingWaveform).timings)

        val blockedAmp = GuidanceHaptics.planEffect("step_free_blocked", hasAmplitudeControl = true)
        assertTrue(blockedAmp is HapticPlan.AmplitudeWaveform)

        val blockedErm = GuidanceHaptics.planEffect("step_free_blocked", hasAmplitudeControl = false)
        assertTrue("budget ERM motor must use timing-only waveform", blockedErm is HapticPlan.TimingWaveform)
        assertAllActivePulsesAtLeast50Ms((blockedErm as HapticPlan.TimingWaveform).timings)
    }

    @Test
    fun erm_fallback_timings_keep_every_pulse_at_least_50ms() {
        val kinds = listOf("tick", "double", "success", "warning", "step_free_blocked")
        for (kind in kinds) {
            val timings = GuidanceHaptics.ermFallbackTimings(kind)
            assertNotNull("expected ERM fallback for $kind", timings)
            assertAllActivePulsesAtLeast50Ms(timings!!)
        }
        assertNull(GuidanceHaptics.ermFallbackTimings("unknown"))
        assertNull(GuidanceHaptics.planEffect("unknown", hasAmplitudeControl = true))
        assertNull(GuidanceHaptics.planEffect("unknown", hasAmplitudeControl = false))
    }

    @Test
    fun vibration_attributes_usage_is_explicit_for_api_33_plus() {
        assertEquals(VibrationAttributes.USAGE_COMMUNICATION_REQUEST, GuidanceHaptics.vibrationUsageFor("tick"))
        assertEquals(VibrationAttributes.USAGE_COMMUNICATION_REQUEST, GuidanceHaptics.vibrationUsageFor("double"))
        assertEquals(VibrationAttributes.USAGE_COMMUNICATION_REQUEST, GuidanceHaptics.vibrationUsageFor("success"))
        assertEquals(VibrationAttributes.USAGE_ALARM, GuidanceHaptics.vibrationUsageFor("warning"))
        assertEquals(VibrationAttributes.USAGE_ALARM, GuidanceHaptics.vibrationUsageFor("step_free_blocked"))
    }

    private fun assertAllActivePulsesAtLeast50Ms(timings: LongArray) {
        assertTrue("waveform must have at least one active pulse", timings.size >= 2)
        // Odd indices are vibrate durations; index 0 is initial delay.
        for (i in 1 until timings.size step 2) {
            assertTrue(
                "pulse at index $i was ${timings[i]} ms (< ${GuidanceHaptics.MIN_ERM_PULSE_MS} ms)",
                timings[i] >= GuidanceHaptics.MIN_ERM_PULSE_MS,
            )
        }
    }
}
