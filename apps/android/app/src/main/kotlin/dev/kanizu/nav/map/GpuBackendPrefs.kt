package dev.kanizu.nav.map

import android.content.Context
import android.os.Build

/**
 * Persists a sticky Vulkan -> OpenGL ES fallback preference keyed to the app version
 * and device GPU/driver fingerprint so broken mobile Vulkan drivers never loop-crash,
 * while an OS or app update automatically re-evaluates Vulkan.
 */
class GpuBackendPrefs(
    private val store: Store,
    private val fingerprint: String,
    private val surfaceLostThreshold: Int = DEFAULT_SURFACE_LOST_THRESHOLD,
    private val surfaceLostWindowMs: Long = DEFAULT_SURFACE_LOST_WINDOW_MS,
    private val attachFailureThreshold: Int = DEFAULT_ATTACH_FAILURE_THRESHOLD,
) {
    interface Store {
        fun getString(key: String): String?
        fun putString(key: String, value: String)
        fun remove(key: String)
    }

    private val lock = Any()
    private var recentLosses = 0
    private var windowStartMs = 0L
    private var hasAttachFailures = false

    init {
        synchronized(lock) {
            hasAttachFailures = readAttachFailCountLocked() > 0
        }
    }

    /** True when sticky OpenGL ES fallback is active for the current app/driver fingerprint. */
    val preferGles: Boolean
        get() = synchronized(lock) { store.getString(KEY_FALLBACK_FP) == fingerprint }

    /**
     * Records a surface attach failure while on Vulkan.
     *
     * - `gpu_device_failed` trips sticky OpenGL ES immediately and returns `true` so the host
     *   retries on GLES without looping.
     * - Transient/ambiguous attach errors (`surface_unusable`, `gpu_validation`, `gpu_unavailable`)
     *   increment a persisted failure counter and only trip sticky GLES once the counter reaches
     *   [attachFailureThreshold] (`>= 2`), preventing a single transient window error from trapping
     *   users on GLES until the next app or OS update.
     */
    fun recordAttachFailure(errorCode: String): Boolean = synchronized(lock) {
        if (store.getString(KEY_FALLBACK_FP) == fingerprint) return false
        when (errorCode) {
            IMMEDIATE_ATTACH_ERROR -> {
                persistStickyGlesLocked()
                true
            }
            in TRANSIENT_ATTACH_ERRORS -> {
                val nextCount = readAttachFailCountLocked() + 1
                if (nextCount >= attachFailureThreshold) {
                    persistStickyGlesLocked()
                    true
                } else {
                    store.putString(KEY_ATTACH_FAIL_FP, fingerprint)
                    store.putString(KEY_ATTACH_FAIL_COUNT, nextCount.toString())
                    hasAttachFailures = true
                    false
                }
            }
            else -> false
        }
    }

    /**
     * Records a `KNZ_SURFACE_LOST` frame. Repeated losses within [surfaceLostWindowMs]
     * while on Vulkan trip the sticky GLES fallback and return `true`.
     */
    fun recordSurfaceLost(nowMs: Long): Boolean = synchronized(lock) {
        if (store.getString(KEY_FALLBACK_FP) == fingerprint) return false
        if (recentLosses == 0 || nowMs - windowStartMs > surfaceLostWindowMs) {
            windowStartMs = nowMs
            recentLosses = 1
        } else {
            recentLosses++
        }
        if (recentLosses >= surfaceLostThreshold) {
            persistStickyGlesLocked()
            return true
        }
        return false
    }

    /** Resets transient surface-loss and attach-failure counters after a healthy presented frame. */
    fun recordPresented() = synchronized(lock) {
        recentLosses = 0
        if (hasAttachFailures) {
            clearAttachFailCountLocked()
        }
    }

    /** Debug reset: clears sticky GLES fallback so the next attach/restart tries Vulkan again. */
    fun resetFallback() = synchronized(lock) {
        recentLosses = 0
        windowStartMs = 0L
        store.remove(KEY_FALLBACK_FP)
        clearAttachFailCountLocked()
    }

    private fun readAttachFailCountLocked(): Int {
        if (store.getString(KEY_ATTACH_FAIL_FP) != fingerprint) return 0
        return store.getString(KEY_ATTACH_FAIL_COUNT)?.toIntOrNull()?.coerceAtLeast(0) ?: 0
    }

    private fun clearAttachFailCountLocked() {
        store.remove(KEY_ATTACH_FAIL_FP)
        store.remove(KEY_ATTACH_FAIL_COUNT)
        hasAttachFailures = false
    }

    private fun persistStickyGlesLocked() {
        store.putString(KEY_FALLBACK_FP, fingerprint)
        recentLosses = 0
        clearAttachFailCountLocked()
    }

    companion object {
        private const val PREFS_NAME = "knz_gpu_backend_prefs"
        private const val KEY_FALLBACK_FP = "sticky_gles_fingerprint"
        private const val KEY_ATTACH_FAIL_FP = "vulkan_attach_fail_fingerprint"
        private const val KEY_ATTACH_FAIL_COUNT = "vulkan_attach_fail_count"
        const val DEFAULT_SURFACE_LOST_THRESHOLD = 2
        const val DEFAULT_SURFACE_LOST_WINDOW_MS = 10_000L
        const val DEFAULT_ATTACH_FAILURE_THRESHOLD = 2

        private const val IMMEDIATE_ATTACH_ERROR = "gpu_device_failed"
        private val TRANSIENT_ATTACH_ERRORS = setOf(
            "gpu_unavailable",
            "surface_unusable",
            "gpu_validation",
        )

        fun of(context: Context): GpuBackendPrefs {
            val prefs = context.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)
            val version = runCatching {
                val info = context.packageManager.getPackageInfo(context.packageName, 0)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) info.longVersionCode else @Suppress("DEPRECATION") info.versionCode.toLong()
            }.getOrDefault(0L)
            val fp = "$version:${Build.FINGERPRINT}:${Build.HARDWARE}"
            return GpuBackendPrefs(
                store = object : Store {
                    override fun getString(key: String): String? = prefs.getString(key, null)
                    override fun putString(key: String, value: String) {
                        prefs.edit().putString(key, value).apply()
                    }
                    override fun remove(key: String) {
                        prefs.edit().remove(key).apply()
                    }
                },
                fingerprint = fp,
            )
        }
    }
}
