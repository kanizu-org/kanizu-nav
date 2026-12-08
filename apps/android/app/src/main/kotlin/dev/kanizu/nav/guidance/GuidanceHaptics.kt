package dev.kanizu.nav.guidance

import android.content.Context
import android.os.Build
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager

/** One primitive pulse inside an API 30+ [VibrationEffect.Composition]. */
internal data class PrimitiveStep(
    val primitiveId: Int,
    val scale: Float = 1f,
    val delayMs: Int = 0,
)

/** Pure haptic synthesis plan so primitive compositions, predefined effects, and budget-motor ERM fallbacks are unit-testable on the JVM. */
internal sealed interface HapticPlan {
    data class Predefined(val effectId: Int) : HapticPlan
    data class Composition(val steps: List<PrimitiveStep>) : HapticPlan
    data class OneShot(val durationMs: Long, val amplitude: Int) : HapticPlan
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
        val sdkInt = Build.VERSION.SDK_INT
        val predefinedSupported = if (hasAmplitude) {
            predefinedEffectIdFor(hapticKind)?.let { isPredefinedEffectSupported(it) } ?: false
        } else {
            false
        }
        val primitivesSupported = if (hasAmplitude && sdkInt >= Build.VERSION_CODES.R) {
            requiredPrimitivesFor(hapticKind, sdkInt)?.let { arePrimitivesSupported(it) } ?: false
        } else {
            false
        }
        val plan = planEffect(
            hapticKind = hapticKind,
            hasAmplitudeControl = hasAmplitude,
            predefinedSupported = predefinedSupported,
            primitivesSupported = primitivesSupported,
            sdkInt = sdkInt,
        ) ?: return
        val effect = runCatching { buildEffect(plan) }.getOrElse {
            // If an OEM rejects a composition or predefined effect, fall back to ERM-safe timing-only pulses (>= 50 ms).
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

    private fun arePrimitivesSupported(primitives: IntArray): Boolean {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            return runCatching {
                vibrator.areAllPrimitivesSupported(*primitives)
            }.getOrDefault(false)
        }
        return false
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

        @Suppress("InlinedApi")
        internal fun requiredPrimitivesFor(
            hapticKind: String,
            sdkInt: Int = Build.VERSION.SDK_INT,
        ): IntArray? {
            if (sdkInt < Build.VERSION_CODES.R) return null
            return when (hapticKind) {
                "turn_right", "turn_left" -> intArrayOf(VibrationEffect.Composition.PRIMITIVE_CLICK)
                "arrival" -> intArrayOf(
                    VibrationEffect.Composition.PRIMITIVE_TICK,
                    VibrationEffect.Composition.PRIMITIVE_CLICK,
                )
                "wrong_floor" -> if (sdkInt >= Build.VERSION_CODES.S) {
                    intArrayOf(VibrationEffect.Composition.PRIMITIVE_THUD)
                } else {
                    null
                }
                else -> null
            }
        }

        @Suppress("InlinedApi")
        internal fun planEffect(
            hapticKind: String,
            hasAmplitudeControl: Boolean,
            predefinedSupported: Boolean = hasAmplitudeControl,
            primitivesSupported: Boolean = false,
            sdkInt: Int = Build.VERSION_CODES.R,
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
                "turn_right" -> {
                    // Three crisp even taps (0 ms, +120 ms, +120 ms).
                    if (sdkInt >= Build.VERSION_CODES.R && primitivesSupported) {
                        HapticPlan.Composition(
                            listOf(
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 0),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 120),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 120),
                            ),
                        )
                    } else {
                        HapticPlan.TimingWaveform(ermFallbackTimings(hapticKind)!!)
                    }
                }
                "turn_left" -> {
                    // Two paired double-taps (CLICK + 70 ms + CLICK, 180 ms pause, CLICK + 70 ms + CLICK).
                    if (sdkInt >= Build.VERSION_CODES.R && primitivesSupported) {
                        HapticPlan.Composition(
                            listOf(
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 0),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 70),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 180),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 70),
                            ),
                        )
                    } else {
                        HapticPlan.TimingWaveform(ermFallbackTimings(hapticKind)!!)
                    }
                }
                "off_route" -> HapticPlan.OneShot(durationMs = 350L, amplitude = 220)
                "wrong_floor" -> {
                    // Two descending heavy thuds on API 31+; ERM-safe timing fallback otherwise.
                    if (sdkInt >= Build.VERSION_CODES.S && primitivesSupported) {
                        HapticPlan.Composition(
                            listOf(
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_THUD, scale = 1.0f, delayMs = 0),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_THUD, scale = 0.65f, delayMs = 160),
                            ),
                        )
                    } else {
                        HapticPlan.TimingWaveform(ermFallbackTimings(hapticKind)!!)
                    }
                }
                "arrival" -> {
                    // Celebratory rising tick -> click pulse.
                    if (sdkInt >= Build.VERSION_CODES.R && primitivesSupported) {
                        HapticPlan.Composition(
                            listOf(
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_TICK, scale = 0.75f, delayMs = 0),
                                PrimitiveStep(VibrationEffect.Composition.PRIMITIVE_CLICK, scale = 1.0f, delayMs = 110),
                            ),
                        )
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
            "turn_right" -> longArrayOf(0, 60, 100, 60, 100, 60)
            "turn_left" -> longArrayOf(0, 55, 65, 55, 180, 55, 65, 55)
            "off_route" -> longArrayOf(0, 350)
            "wrong_floor" -> longArrayOf(0, 140, 100, 80)
            "arrival" -> longArrayOf(0, 60, 80, 140)
            "warning" -> longArrayOf(0, 100, 70, 100, 70, 100)
            "step_free_blocked" -> longArrayOf(0, 150, 100, 150, 100, 200)
            else -> null
        }

        @Suppress("InlinedApi")
        internal fun vibrationUsageFor(hapticKind: String): Int = when (hapticKind) {
            "warning", "step_free_blocked", "off_route", "wrong_floor" -> VibrationAttributes.USAGE_ALARM
            else -> VibrationAttributes.USAGE_COMMUNICATION_REQUEST
        }

        private fun buildEffect(plan: HapticPlan): VibrationEffect = when (plan) {
            is HapticPlan.Predefined -> VibrationEffect.createPredefined(plan.effectId)
            is HapticPlan.Composition -> {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                    val composition = VibrationEffect.startComposition()
                    for (step in plan.steps) {
                        composition.addPrimitive(step.primitiveId, step.scale, step.delayMs)
                    }
                    composition.compose()
                } else {
                    error("VibrationEffect.Composition requires API 30+")
                }
            }
            is HapticPlan.OneShot -> VibrationEffect.createOneShot(plan.durationMs, plan.amplitude)
            is HapticPlan.AmplitudeWaveform -> VibrationEffect.createWaveform(plan.timings, plan.amplitudes, -1)
            is HapticPlan.TimingWaveform -> VibrationEffect.createWaveform(plan.timings, -1)
        }
    }
}
