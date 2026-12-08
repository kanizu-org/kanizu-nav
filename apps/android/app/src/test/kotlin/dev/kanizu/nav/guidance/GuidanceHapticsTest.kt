package dev.kanizu.nav.guidance

import android.os.Build
import android.os.VibrationAttributes
import android.os.VibrationEffect
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class GuidanceHapticsTest {

    private val allKnownKinds = listOf(
        "tick",
        "double",
        "success",
        "warning",
        "step_free_blocked",
        "turn_left",
        "turn_right",
        "off_route",
        "wrong_floor",
        "arrival",
    )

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
    fun directional_kinds_use_primitive_compositions_on_supported_api_30_and_31_plus() {
        val right = GuidanceHaptics.planEffect(
            "turn_right",
            hasAmplitudeControl = true,
            primitivesSupported = true,
            sdkInt = Build.VERSION_CODES.R,
        )
        assertEquals(
            HapticPlan.Composition(
                listOf(
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 0),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 120),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 120),
                ),
            ),
            right,
        )

        val left = GuidanceHaptics.planEffect(
            "turn_left",
            hasAmplitudeControl = true,
            primitivesSupported = true,
            sdkInt = Build.VERSION_CODES.R,
        )
        assertEquals(
            HapticPlan.Composition(
                listOf(
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 0),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 70),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 180),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 70),
                ),
            ),
            left,
        )
        assertFalse("turn_left and turn_right compositions must be distinct", left == right)

        val offRoute = GuidanceHaptics.planEffect(
            "off_route",
            hasAmplitudeControl = true,
            primitivesSupported = true,
            sdkInt = Build.VERSION_CODES.R,
        )
        assertEquals(HapticPlan.OneShot(durationMs = 350L, amplitude = 220), offRoute)

        val wrongFloor31 = GuidanceHaptics.planEffect(
            "wrong_floor",
            hasAmplitudeControl = true,
            primitivesSupported = true,
            sdkInt = Build.VERSION_CODES.S,
        )
        assertEquals(
            HapticPlan.Composition(
                listOf(
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_THUD, 1.0f, 0),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_THUD, 0.65f, 160),
                ),
            ),
            wrongFloor31,
        )

        val arrival = GuidanceHaptics.planEffect(
            "arrival",
            hasAmplitudeControl = true,
            primitivesSupported = true,
            sdkInt = Build.VERSION_CODES.R,
        )
        assertEquals(
            HapticPlan.Composition(
                listOf(
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_TICK, 0.75f, 0),
                    PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, 1.0f, 110),
                ),
            ),
            arrival,
        )
    }

    @Test
    fun api_29_and_unsupported_primitives_fall_back_to_erm_safe_timing_waveforms() {
        val composedKinds = listOf("turn_left", "turn_right", "wrong_floor", "arrival")
        for (kind in composedKinds) {
            val api29 = GuidanceHaptics.planEffect(
                kind,
                hasAmplitudeControl = true,
                primitivesSupported = true,
                sdkInt = Build.VERSION_CODES.Q,
            )
            assertTrue("API 29 ($kind) must use TimingWaveform, got $api29", api29 is HapticPlan.TimingWaveform)
            assertAllActivePulsesAtLeast50Ms((api29 as HapticPlan.TimingWaveform).timings)

            val unsupported = GuidanceHaptics.planEffect(
                kind,
                hasAmplitudeControl = true,
                primitivesSupported = false,
                sdkInt = Build.VERSION_CODES.S,
            )
            assertTrue("unsupported primitives ($kind) must use TimingWaveform, got $unsupported", unsupported is HapticPlan.TimingWaveform)
            assertAllActivePulsesAtLeast50Ms((unsupported as HapticPlan.TimingWaveform).timings)
        }

        // API 30 lacks PRIMITIVE_THUD (API 31+), so wrong_floor cleanly falls back to TimingWaveform on API 30.
        assertNull(GuidanceHaptics.requiredPrimitivesFor("wrong_floor", sdkInt = Build.VERSION_CODES.R))
        val wrongFloor30 = GuidanceHaptics.planEffect(
            "wrong_floor",
            hasAmplitudeControl = true,
            primitivesSupported = true,
            sdkInt = Build.VERSION_CODES.R,
        )
        assertTrue(wrongFloor30 is HapticPlan.TimingWaveform)
        assertAllActivePulsesAtLeast50Ms((wrongFloor30 as HapticPlan.TimingWaveform).timings)
    }

    @Test
    fun budget_erm_motor_without_amplitude_control_always_uses_long_timing_waveforms() {
        for (kind in allKnownKinds) {
            val plan = GuidanceHaptics.planEffect(
                kind,
                hasAmplitudeControl = false,
                predefinedSupported = true,
                primitivesSupported = true,
                sdkInt = Build.VERSION_CODES.S,
            )
            assertTrue("budget ERM motor ($kind) must use TimingWaveform, got $plan", plan is HapticPlan.TimingWaveform)
            assertAllActivePulsesAtLeast50Ms((plan as HapticPlan.TimingWaveform).timings)
        }

        // ERM fallback preserves recognizable 3-beat right vs paired-double left vs long off-route buzz.
        val rightTimings = GuidanceHaptics.ermFallbackTimings("turn_right")!!
        val leftTimings = GuidanceHaptics.ermFallbackTimings("turn_left")!!
        val offRouteTimings = GuidanceHaptics.ermFallbackTimings("off_route")!!
        assertEquals(3, activePulseCount(rightTimings))
        assertEquals(4, activePulseCount(leftTimings))
        assertFalse(rightTimings.contentEquals(leftTimings))
        assertArrayEquals(longArrayOf(0, 350), offRouteTimings)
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
        for (kind in allKnownKinds) {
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
        assertEquals(VibrationAttributes.USAGE_COMMUNICATION_REQUEST, GuidanceHaptics.vibrationUsageFor("turn_left"))
        assertEquals(VibrationAttributes.USAGE_COMMUNICATION_REQUEST, GuidanceHaptics.vibrationUsageFor("turn_right"))
        assertEquals(VibrationAttributes.USAGE_COMMUNICATION_REQUEST, GuidanceHaptics.vibrationUsageFor("arrival"))
        assertEquals(VibrationAttributes.USAGE_ALARM, GuidanceHaptics.vibrationUsageFor("warning"))
        assertEquals(VibrationAttributes.USAGE_ALARM, GuidanceHaptics.vibrationUsageFor("step_free_blocked"))
        assertEquals(VibrationAttributes.USAGE_ALARM, GuidanceHaptics.vibrationUsageFor("off_route"))
        assertEquals(VibrationAttributes.USAGE_ALARM, GuidanceHaptics.vibrationUsageFor("wrong_floor"))
    }

    private fun activePulseCount(timings: LongArray): Int = timings.size / 2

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
