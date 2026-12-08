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
) {
    interface Store {
        fun getString(key: String): String?
        fun putString(key: String, value: String)
        fun remove(key: String)
    }

    private var recentLosses = 0
    private var windowStartMs = 0L

    /** True when sticky OpenGL ES fallback is active for the current app/driver fingerprint. */
    val preferGles: Boolean
        get() = store.getString(KEY_FALLBACK_FP) == fingerprint

    /**
     * Records a surface attach failure. If not already on GLES and [errorCode] indicates a
     * GPU/driver/surface creation failure, persists sticky GLES fallback and returns `true`
     * so the host retries immediately on OpenGL ES.
     */
    fun recordAttachFailure(errorCode: String): Boolean {
        if (preferGles) return false
        if (errorCode !in RECOVERABLE_ATTACH_ERRORS) return false
        store.putString(KEY_FALLBACK_FP, fingerprint)
        recentLosses = 0
        return true
    }

    /**
     * Records a `KNZ_SURFACE_LOST` frame. Repeated losses within [surfaceLostWindowMs]
     * while on Vulkan trip the sticky GLES fallback and return `true`.
     */
    fun recordSurfaceLost(nowMs: Long): Boolean {
        if (preferGles) return false
        if (recentLosses == 0 || nowMs - windowStartMs > surfaceLostWindowMs) {
            windowStartMs = nowMs
            recentLosses = 1
        } else {
            recentLosses++
        }
        if (recentLosses >= surfaceLostThreshold) {
            store.putString(KEY_FALLBACK_FP, fingerprint)
            recentLosses = 0
            return true
        }
        return false
    }

    /** Resets the consecutive surface-loss counter after a healthy presented frame. */
    fun recordPresented() {
        recentLosses = 0
    }

    /** Debug reset: clears sticky GLES fallback so the next attach/restart tries Vulkan again. */
    fun resetFallback() {
        recentLosses = 0
        windowStartMs = 0L
        store.remove(KEY_FALLBACK_FP)
    }

    companion object {
        private const val PREFS_NAME = "knz_gpu_backend_prefs"
        private const val KEY_FALLBACK_FP = "sticky_gles_fingerprint"
        const val DEFAULT_SURFACE_LOST_THRESHOLD = 2
        const val DEFAULT_SURFACE_LOST_WINDOW_MS = 10_000L

        private val RECOVERABLE_ATTACH_ERRORS = setOf(
            "gpu_unavailable",
            "gpu_device_failed",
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
