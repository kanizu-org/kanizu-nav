package dev.kanizu.nav.map

import android.content.Context
import android.os.Build
import android.os.PowerManager

/**
 * Pure 4-tier thermal ladder constants matching Rust `knz_scene::ThermalTier` and Gem #8.
 * Never toggles MSAA at runtime.
 */
object ThermalLadder {
    const val TIER_NOMINAL = 0
    const val TIER_FAIR = 1
    const val TIER_SERIOUS = 2
    const val TIER_CRITICAL = 3

    /** Gem #8 native backing-store scale cap on 3x+ phones (`2.0x` at Nominal). */
    const val NATIVE_SCALE_CAP = 2.0f

    /** Maximum render backing-store scale factor for [tier]. */
    fun scaleCapForTier(tier: Int): Float = when (tier.coerceIn(TIER_NOMINAL, TIER_CRITICAL)) {
        TIER_NOMINAL -> NATIVE_SCALE_CAP
        TIER_FAIR -> 1.75f
        TIER_SERIOUS -> 1.5f
        else -> 1.25f
    }

    /** Maps Android `PowerManager.THERMAL_STATUS_*` constants (API 29+) to our 0..=3 ladder. */
    fun tierFromAndroidStatus(status: Int): Int = when (status) {
        PowerManager.THERMAL_STATUS_NONE,
        PowerManager.THERMAL_STATUS_LIGHT,
        -> TIER_NOMINAL
        PowerManager.THERMAL_STATUS_MODERATE -> TIER_FAIR
        PowerManager.THERMAL_STATUS_SEVERE -> TIER_SERIOUS
        else -> if (status >= PowerManager.THERMAL_STATUS_CRITICAL) TIER_CRITICAL else TIER_NOMINAL
    }
}

/**
 * Bridges Android API 29+ `PowerManager.addThermalStatusListener` into [onTierChanged],
 * cleaning up the listener on [stop]. Safe no-op on API < 29.
 */
class ThermalMonitor(
    context: Context,
    private val onTierChanged: (Int) -> Unit,
) {
    private val powerManager: PowerManager? = context.getSystemService(PowerManager::class.java)
    private var listener: PowerManager.OnThermalStatusChangedListener? = null
    private var lastTier = ThermalLadder.TIER_NOMINAL

    fun start() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val pm = powerManager ?: return
        if (listener != null) return
        val initial = ThermalLadder.tierFromAndroidStatus(pm.currentThermalStatus)
        lastTier = initial
        onTierChanged(initial)
        val l = PowerManager.OnThermalStatusChangedListener { status ->
            val next = ThermalLadder.tierFromAndroidStatus(status)
            if (next != lastTier) {
                lastTier = next
                onTierChanged(next)
            }
        }
        listener = l
        pm.addThermalStatusListener(l)
    }

    fun stop() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val l = listener ?: return
        listener = null
        powerManager?.removeThermalStatusListener(l)
    }
}
