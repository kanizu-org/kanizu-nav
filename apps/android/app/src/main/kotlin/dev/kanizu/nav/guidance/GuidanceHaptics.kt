package dev.kanizu.nav.guidance

import android.content.Context
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager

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
        val effect = when (hapticKind) {
            "tick" -> createTick()
            "double" -> createDouble()
            "warning" -> createWarning()
            "success" -> createSuccess()
            "step_free_blocked" -> createStepFreeBlocked()
            else -> return
        }
        runCatching { vibrator.vibrate(effect) }
    }

    companion object {
        private fun createTick() =
            VibrationEffect.createOneShot(30, VibrationEffect.DEFAULT_AMPLITUDE)

        private fun createDouble() =
            VibrationEffect.createWaveform(longArrayOf(0, 60, 80, 60), intArrayOf(0, 180, 0, 180), -1)

        private fun createWarning() =
            VibrationEffect.createWaveform(longArrayOf(0, 100, 60, 100, 60, 100), intArrayOf(0, 255, 0, 200, 0, 255), -1)

        private fun createSuccess() =
            VibrationEffect.createOneShot(120, 160)

        private fun createStepFreeBlocked() =
            VibrationEffect.createWaveform(longArrayOf(0, 150, 100, 150, 100, 200), intArrayOf(0, 255, 0, 255, 0, 200), -1)
    }
}
