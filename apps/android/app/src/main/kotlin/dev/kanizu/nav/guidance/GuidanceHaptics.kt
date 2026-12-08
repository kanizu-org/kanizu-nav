package dev.kanizu.nav.guidance

import android.content.Context
import android.os.Build
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager

/** Pure haptic synthesis plan so budget-motor ERM fallbacks and predefined effects are unit-testable on the JVM. */
internal sealed interface HapticPlan {
    data class Predefined(val effectId: Int) : HapticPlan
    data class AmplitudeWaveform(val timings: LongArray, val amplitudes: IntArray) : HapticPlan
    data class TimingWaveform(val timings: LongArray) : HapticPlan
}

class GuidanceHaptics(context: Context) {
    private val vibrator: Vibrator = if (Build.VERSION.SDK_INT >= 31) {
        (context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as VibratorManager).defaultVibrator
    } else {
        @Suppress("DEPRECATION")
        context.getSystemService(Context.VIBRATOR_SERVICE) as Vibrator
    }

    var enabled = true
    var fingerDown = false

    fun pulse(hapticKind: String?) {
        if (!enabled || fingerDown || hapticKind == null) return
        if (!vibrator.hasVibrator()) return
        val hasAmplitude = runCatching { vibrator.hasAmplitudeControl() }.getOrDefault(false)
        val predefinedSupported = if (hasAmplitude) {
            predefinedEffectIdFor(hapticKind)?.let { isPredefinedEffectSupported(it) } ?: false
        } else {
            false
        }
        val plan = planEffect(
            hapticKind = hapticKind,
            hasAmplitudeControl = hasAmplitude,
            predefinedSupported = predefinedSupported,
        ) ?: return
        val effect = runCatching { buildEffect(plan) }.getOrElse {
            // If an OEM rejects a predefined effect, fall back to ERM-safe timing-only pulses (>= 50 ms).
            val fallback = ermFallbackTimings(hapticKind) ?: return
            VibrationEffect.createWaveform(fallback, -1)
        }
        runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                val attrs = VibrationAttributes.Builder()
                    .setUsage(vibrationUsageFor(hapticKind))
                    .build()
                vibrator.vibrate(effect, attrs)
            } else {
                @Suppress("DEPRECATION")
                vibrator.vibrate(effect)
            }
        }
    }

    private fun isPredefinedEffectSupported(effectId: Int): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return runCatching {
                vibrator.areAllEffectsSupported(effectId) == Vibrator.VIBRATION_EFFECT_SUPPORT_YES
            }.getOrDefault(false)
        }
        return true
    }

    companion object {
        /** Minimum active pulse duration (ms) so budget ERM motors always spin up perceptibly. */
        const val MIN_ERM_PULSE_MS = 50L

        internal fun predefinedEffectIdFor(hapticKind: String): Int? = when (hapticKind) {
            "tick" -> VibrationEffect.EFFECT_TICK
            "double" -> VibrationEffect.EFFECT_DOUBLE_CLICK
            "success" -> VibrationEffect.EFFECT_HEAVY_CLICK
            else -> null
        }

        internal fun planEffect(
            hapticKind: String,
            hasAmplitudeControl: Boolean,
            predefinedSupported: Boolean = hasAmplitudeControl,
        ): HapticPlan? {
            if (!hasAmplitudeControl) {
                return ermFallbackTimings(hapticKind)?.let { HapticPlan.TimingWaveform(it) }
            }
            return when (hapticKind) {
                "tick", "double", "success" -> {
                    val effectId = predefinedEffectIdFor(hapticKind)!!
                    if (predefinedSupported) {
                        HapticPlan.Predefined(effectId)
                    } else {
                        HapticPlan.TimingWaveform(ermFallbackTimings(hapticKind)!!)
                    }
                }
                "warning" -> HapticPlan.AmplitudeWaveform(
                    timings = longArrayOf(0, 100, 60, 100, 60, 100),
                    amplitudes = intArrayOf(0, 255, 0, 200, 0, 255),
                )
                "step_free_blocked" -> HapticPlan.AmplitudeWaveform(
                    timings = longArrayOf(0, 150, 100, 150, 100, 200),
                    amplitudes = intArrayOf(0, 255, 0, 255, 0, 200),
                )
                else -> null
            }
        }

        /** Timing-only fallback waveforms for budget ERM motors; every active pulse is >= [MIN_ERM_PULSE_MS]. */
        internal fun ermFallbackTimings(hapticKind: String): LongArray? = when (hapticKind) {
            "tick" -> longArrayOf(0, 60)
            "double" -> longArrayOf(0, 60, 80, 60)
            "success" -> longArrayOf(0, 120)
            "warning" -> longArrayOf(0, 100, 70, 100, 70, 100)
            "step_free_blocked" -> longArrayOf(0, 150, 100, 150, 100, 200)
            else -> null
        }

        internal fun vibrationUsageFor(hapticKind: String): Int = when (hapticKind) {
            "warning", "step_free_blocked" -> VibrationAttributes.USAGE_ALARM
            else -> VibrationAttributes.USAGE_COMMUNICATION_REQUEST
        }

        private fun buildEffect(plan: HapticPlan): VibrationEffect = when (plan) {
            is HapticPlan.Predefined -> VibrationEffect.createPredefined(plan.effectId)
            is HapticPlan.AmplitudeWaveform -> VibrationEffect.createWaveform(plan.timings, plan.amplitudes, -1)
            is HapticPlan.TimingWaveform -> VibrationEffect.createWaveform(plan.timings, -1)
        }
    }
}
