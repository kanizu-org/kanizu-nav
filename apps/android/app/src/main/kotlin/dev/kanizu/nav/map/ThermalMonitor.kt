package dev.kanizu.nav.map

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import androidx.core.content.ContextCompat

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

    /** ADPF `getThermalHeadroom(30)` threshold for early shedding (`TIER_FAIR`). */
    const val HEADROOM_FAIR_THRESHOLD = 0.85f

    /** ADPF `getThermalHeadroom(30)` threshold for aggressive shedding (`TIER_SERIOUS`). */
    const val HEADROOM_SERIOUS_THRESHOLD = 0.95f

    /** Maximum render backing-store scale factor for [tier]. */
    fun scaleCapForTier(tier: Int): Float = when (tier.coerceIn(TIER_NOMINAL, TIER_CRITICAL)) {
        TIER_NOMINAL -> NATIVE_SCALE_CAP
        TIER_FAIR -> 1.75f
        TIER_SERIOUS -> 1.5f
        else -> 1.25f
    }

    /**
     * Maps Android `PowerManager.THERMAL_STATUS_*` constants (API 29+) to our `0..=3` ladder.
     * `THERMAL_STATUS_LIGHT` maps to [TIER_FAIR] to capture the early shedding window.
     */
    fun tierFromAndroidStatus(status: Int): Int = when (status) {
        PowerManager.THERMAL_STATUS_NONE -> TIER_NOMINAL
        PowerManager.THERMAL_STATUS_LIGHT,
        PowerManager.THERMAL_STATUS_MODERATE,
        -> TIER_FAIR
        PowerManager.THERMAL_STATUS_SEVERE -> TIER_SERIOUS
        else -> if (status >= PowerManager.THERMAL_STATUS_CRITICAL) TIER_CRITICAL else TIER_NOMINAL
    }

    /**
     * Maps ADPF `PowerManager.getThermalHeadroom(30)` output (API 30+) to a thermal tier, or
     * returns `null` when the value is `NaN`, infinite, or negative (unsupported / rate-limited).
     */
    fun tierFromHeadroom(headroom: Float): Int? {
        if (!headroom.isFinite() || headroom < 0f) return null
        return when {
            headroom < HEADROOM_FAIR_THRESHOLD -> TIER_NOMINAL
            headroom < HEADROOM_SERIOUS_THRESHOLD -> TIER_FAIR
            else -> TIER_SERIOUS
        }
    }
}

/** Lock-free telemetry snapshot exposed by [ThermalMonitor] for field trace diagnostics. */
data class ThermalSnapshot(
    val tier: Int,
    val headroom: Float?,
    val lowPowerMode: Boolean,
)

/**
 * Pure, clock-injectable closed-loop thermal governor combining:
 * - Android thermal status (`PowerManager.THERMAL_STATUS_*`)
 * - ADPF predictive thermal headroom (`PowerManager.getThermalHeadroom(30)`)
 * - Battery Saver / Low Power Mode floor (`>= TIER_SERIOUS`)
 *
 * Hysteresis policy:
 * - **Worsening (`rawTier > effectiveTier`):** downshifts immediately and cancels any cooling timer.
 * - **Cooling (`rawTier < effectiveTier`):** holds [effectiveTier] until `rawTier` stays strictly
 *   below [effectiveTier] continuously for at least [upshiftCooldownMs] (default `60_000L` ms).
 *   If heat returns to `>= effectiveTier` before cooldown completes, the timer resets.
 */
class ThermalGovernor(
    private val upshiftCooldownMs: Long = UPSHIFT_COOLDOWN_MS,
    initialTier: Int = ThermalLadder.TIER_NOMINAL,
) {
    var effectiveTier: Int = initialTier.coerceIn(ThermalLadder.TIER_NOMINAL, ThermalLadder.TIER_CRITICAL)
        private set

    var rawTier: Int = effectiveTier
        private set

    var statusTier: Int = effectiveTier
        private set

    var headroomTier: Int? = null
        private set

    var lastHeadroom: Float? = null
        private set

    var powerSaveMode: Boolean = false
        private set

    var coolingSinceMs: Long? = null
        private set

    fun updateStatus(androidStatus: Int, nowMs: Long): Int {
        statusTier = ThermalLadder.tierFromAndroidStatus(androidStatus)
        return recompute(nowMs)
    }

    fun updateStatusTier(tier: Int, nowMs: Long): Int {
        statusTier = tier.coerceIn(ThermalLadder.TIER_NOMINAL, ThermalLadder.TIER_CRITICAL)
        return recompute(nowMs)
    }

    fun updateHeadroom(headroom: Float, nowMs: Long): Int {
        val mapped = ThermalLadder.tierFromHeadroom(headroom)
        if (mapped != null) {
            lastHeadroom = headroom
            headroomTier = mapped
        } else {
            lastHeadroom = null
            headroomTier = null
        }
        return recompute(nowMs)
    }

    fun updatePowerSaveMode(enabled: Boolean, nowMs: Long): Int {
        powerSaveMode = enabled
        return recompute(nowMs)
    }

    /** Re-evaluates pending cooling hysteresis at [nowMs] without altering current inputs. */
    fun tick(nowMs: Long): Int = recompute(nowMs)

    /**
     * Milliseconds remaining before a pending cooling upshift takes effect, or `null` when not
     * currently cooling below [effectiveTier].
     */
    fun remainingCooldownMs(nowMs: Long): Long? {
        if (rawTier >= effectiveTier) return null
        val since = coolingSinceMs ?: return upshiftCooldownMs.coerceAtLeast(0L)
        return (upshiftCooldownMs - (nowMs - since)).coerceAtLeast(0L)
    }

    fun snapshot(): ThermalSnapshot = ThermalSnapshot(
        tier = effectiveTier,
        headroom = lastHeadroom,
        lowPowerMode = powerSaveMode,
    )

    private fun recompute(nowMs: Long): Int {
        val powerFloor = if (powerSaveMode) ThermalLadder.TIER_SERIOUS else ThermalLadder.TIER_NOMINAL
        val nextRaw = maxOf(statusTier, headroomTier ?: ThermalLadder.TIER_NOMINAL, powerFloor)
        rawTier = nextRaw

        when {
            nextRaw > effectiveTier -> {
                effectiveTier = nextRaw
                coolingSinceMs = null
            }
            nextRaw == effectiveTier -> {
                coolingSinceMs = null
            }
            else -> {
                if (upshiftCooldownMs <= 0L) {
                    effectiveTier = nextRaw
                    coolingSinceMs = null
                } else {
                    val since = coolingSinceMs
                    if (since == null) {
                        coolingSinceMs = nowMs
                    } else if (nowMs - since >= upshiftCooldownMs) {
                        effectiveTier = nextRaw
                        coolingSinceMs = null
                    }
                }
            }
        }
        return effectiveTier
    }

    companion object {
        const val UPSHIFT_COOLDOWN_MS = 60_000L
    }
}

/**
 * Bridges Android API 29+ `PowerManager.addThermalStatusListener`, API 30+ ADPF
 * `PowerManager.getThermalHeadroom(30)` (strictly single-threaded on the main looper at
 * `>= 15 s` intervals to respect ADPF's `>= 10 s` rate limit), and
 * `PowerManager.ACTION_POWER_SAVE_MODE_CHANGED` into [ThermalGovernor] and [onTierChanged].
 */
class ThermalMonitor(
    context: Context,
    private val monotonicMs: () -> Long = SystemClock::elapsedRealtime,
    private val onTierChanged: (Int) -> Unit,
) {
    private val appContext = context.applicationContext
    private val powerManager: PowerManager? = appContext.getSystemService(PowerManager::class.java)
    private val mainHandler = Handler(Looper.getMainLooper())
    private val governor = ThermalGovernor()

    private var started = false
    private var listener: PowerManager.OnThermalStatusChangedListener? = null
    private var powerSaveReceiver: BroadcastReceiver? = null
    private var lastDispatchedTier = -1
    private var lastHeadroomPollMs = Long.MIN_VALUE

    @Volatile
    private var latestSnapshot = governor.snapshot()

    /** Latest governed thermal/power snapshot for lock-free reads from trace recorders. */
    val snapshot: ThermalSnapshot
        get() = latestSnapshot

    private val headroomPollRunnable = object : Runnable {
        override fun run() {
            if (!started) return
            pollHeadroomOnMain()
            if (started) {
                mainHandler.postDelayed(this, HEADROOM_POLL_INTERVAL_MS)
            }
        }
    }

    private val cooldownCheckRunnable = Runnable {
        if (!started) return@Runnable
        val now = monotonicMs()
        governor.tick(now)
        publishAndScheduleCooldown(now)
    }

    fun start() {
        runOnMain { startOnMain() }
    }

    fun stop() {
        runOnMain { stopOnMain() }
    }

    private fun startOnMain() {
        if (started) return
        val pm = powerManager ?: return
        started = true
        val now = monotonicMs()

        governor.updatePowerSaveMode(pm.isPowerSaveMode, now)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            governor.updateStatus(pm.currentThermalStatus, now)
            val l = PowerManager.OnThermalStatusChangedListener { status ->
                if (!started) return@OnThermalStatusChangedListener
                val ts = monotonicMs()
                governor.updateStatus(status, ts)
                publishAndScheduleCooldown(ts)
            }
            listener = l
            pm.addThermalStatusListener(appContext.mainExecutor, l)
        }

        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context?, intent: Intent?) {
                if (intent?.action != PowerManager.ACTION_POWER_SAVE_MODE_CHANGED) return
                runOnMain {
                    if (!started) return@runOnMain
                    val ts = monotonicMs()
                    governor.updatePowerSaveMode(pm.isPowerSaveMode, ts)
                    publishAndScheduleCooldown(ts)
                }
            }
        }
        powerSaveReceiver = receiver
        ContextCompat.registerReceiver(
            appContext,
            receiver,
            IntentFilter(PowerManager.ACTION_POWER_SAVE_MODE_CHANGED),
            ContextCompat.RECEIVER_NOT_EXPORTED,
        )

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val elapsedSinceLastPoll = if (lastHeadroomPollMs == Long.MIN_VALUE) {
                HEADROOM_POLL_INTERVAL_MS
            } else {
                (now - lastHeadroomPollMs).coerceAtLeast(0L)
            }
            if (elapsedSinceLastPoll >= HEADROOM_POLL_INTERVAL_MS) {
                pollHeadroomOnMain()
                mainHandler.postDelayed(headroomPollRunnable, HEADROOM_POLL_INTERVAL_MS)
            } else {
                publishAndScheduleCooldown(now)
                mainHandler.postDelayed(headroomPollRunnable, HEADROOM_POLL_INTERVAL_MS - elapsedSinceLastPoll)
            }
        } else {
            publishAndScheduleCooldown(now)
        }
    }

    private fun stopOnMain() {
        if (!started) return
        started = false
        mainHandler.removeCallbacks(headroomPollRunnable)
        mainHandler.removeCallbacks(cooldownCheckRunnable)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            listener?.let { l ->
                runCatching { powerManager?.removeThermalStatusListener(l) }
            }
            listener = null
        }
        powerSaveReceiver?.let { r ->
            runCatching { appContext.unregisterReceiver(r) }
        }
        powerSaveReceiver = null
    }

    private fun pollHeadroomOnMain() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return
        val pm = powerManager ?: return
        val now = monotonicMs()
        if (lastHeadroomPollMs != Long.MIN_VALUE && (now - lastHeadroomPollMs) < HEADROOM_POLL_INTERVAL_MS) {
            return
        }
        lastHeadroomPollMs = now
        val headroom = runCatching { pm.getThermalHeadroom(HEADROOM_FORECAST_SECONDS) }.getOrDefault(Float.NaN)
        governor.updateHeadroom(headroom, now)
        publishAndScheduleCooldown(now)
    }

    private fun publishAndScheduleCooldown(nowMs: Long) {
        val snap = governor.snapshot()
        latestSnapshot = snap
        mainHandler.removeCallbacks(cooldownCheckRunnable)
        val remaining = governor.remainingCooldownMs(nowMs)
        if (started && remaining != null) {
            mainHandler.postDelayed(cooldownCheckRunnable, remaining + COOLDOWN_JITTER_MARGIN_MS)
        }
        if (snap.tier != lastDispatchedTier) {
            lastDispatchedTier = snap.tier
            onTierChanged(snap.tier)
        }
    }

    private fun runOnMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            block()
        } else {
            mainHandler.post(block)
        }
    }

    companion object {
        /** ADPF `getThermalHeadroom` forecast window in seconds. */
        const val HEADROOM_FORECAST_SECONDS = 30
        /** Strict single-thread polling interval (`>= 10 s` ADPF rate-limit guard). */
        const val HEADROOM_POLL_INTERVAL_MS = 15_000L
        /** Small margin so cooldown callbacks fire after `nowMs - coolingSinceMs >= UPSHIFT_COOLDOWN_MS`. */
        private const val COOLDOWN_JITTER_MARGIN_MS = 50L
    }
}
