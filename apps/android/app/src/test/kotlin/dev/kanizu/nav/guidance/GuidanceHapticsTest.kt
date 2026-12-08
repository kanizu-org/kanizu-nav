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
    fun tick_double_and_success_use_predefined_when_amplitude_and_effect_supported() {
        assertEquals(
            HapticPlan.Predefined(VibrationEffect.EFFECT_TICK),
            GuidanceHaptics.planEffect("tick", hasAmplitudeControl = true, predefinedSupported = true),
        )
        assertEquals(
            HapticPlan.Predefined(VibrationEffect.EFFECT_DOUBLE_CLICK),
            GuidanceHaptics.planEffect("double", hasAmplitudeControl = true, predefinedSupported = true),
        )
        assertEquals(
            HapticPlan.Predefined(VibrationEffect.EFFECT_HEAVY_CLICK),
            GuidanceHaptics.planEffect("success", hasAmplitudeControl = true, predefinedSupported = true),
        )
    }

    @Test
    fun budget_erm_motor_without_amplitude_control_always_uses_long_timing_waveforms() {
        val kinds = listOf("tick", "double", "success", "warning", "step_free_blocked")
        for (kind in kinds) {
            val plan = GuidanceHaptics.planEffect(kind, hasAmplitudeControl = false, predefinedSupported = true)
            assertTrue("budget ERM motor ($kind) must use TimingWaveform, got $plan", plan is HapticPlan.TimingWaveform)
            assertAllActivePulsesAtLeast50Ms((plan as HapticPlan.TimingWaveform).timings)
        }
    }

    @Test
    fun unsupported_predefined_effect_falls_back_to_long_timing_waveform() {
        for (kind in listOf("tick", "double", "success")) {
            val plan = GuidanceHaptics.planEffect(kind, hasAmplitudeControl = true, predefinedSupported = false)
            assertTrue("unsupported predefined ($kind) must fall back to TimingWaveform", plan is HapticPlan.TimingWaveform)
            assertAllActivePulsesAtLeast50Ms((plan as HapticPlan.TimingWaveform).timings)
        }
    }

    @Test
    fun warning_and_step_free_blocked_adapt_to_amplitude_control_capability() {
        val warnAmp = GuidanceHaptics.planEffect("warning", hasAmplitudeControl = true, predefinedSupported = true)
        assertTrue(warnAmp is HapticPlan.AmplitudeWaveform)

        val warnErm = GuidanceHaptics.planEffect("warning", hasAmplitudeControl = false)
        assertTrue("budget ERM motor must use timing-only waveform", warnErm is HapticPlan.TimingWaveform)
        assertAllActivePulsesAtLeast50Ms((warnErm as HapticPlan.TimingWaveform).timings)

        val blockedAmp = GuidanceHaptics.planEffect("step_free_blocked", hasAmplitudeControl = true, predefinedSupported = true)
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
