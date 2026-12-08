package dev.kanizu.nav

import android.Manifest
import android.app.Activity
import android.content.Context
import android.os.Build
import android.os.Bundle
import android.os.Debug
import android.os.Handler
import android.os.HandlerThread
import android.os.SystemClock
import android.util.Log
import android.view.FrameMetrics
import android.view.View
import android.view.ViewGroup
import android.view.Window
import android.view.WindowManager
import androidx.compose.ui.test.SemanticsMatcher
import androidx.compose.ui.test.junit4.ComposeTestRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.lifecycle.ViewModelProvider
import androidx.test.platform.app.InstrumentationRegistry
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.map.MapSurfaceView
import dev.kanizu.nav.state.OnboardingPrefsKeys
import dev.kanizu.nav.state.StationController
import dev.kanizu.nav.ui.PackageEntry
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import java.io.File
import java.io.FileOutputStream
import java.io.FilterOutputStream
import java.io.OutputStream
import java.security.MessageDigest
import java.util.Locale
import java.util.TreeMap
import java.util.zip.CRC32
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.sin
import kotlin.math.sqrt

internal object HardwareTestSupport {
    const val PERF_TAG = "KanizuHwPerf"
    const val DEFAULT_TIMEOUT_MS = 20_000L

    fun targetContext(): Context = InstrumentationRegistry.getInstrumentation().targetContext

    /** Grants optional runtime permissions via UiAutomation; safely no-ops if restricted. */
    fun grantOptionalRuntimePermissions(context: Context = targetContext()) {
        val automation = runCatching { InstrumentationRegistry.getInstrumentation().uiAutomation }.getOrNull() ?: return
        val pkg = context.packageName
        val perms = buildList {
            add(Manifest.permission.ACCESS_FINE_LOCATION)
            add(Manifest.permission.ACCESS_COARSE_LOCATION)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                add(Manifest.permission.ACTIVITY_RECOGNITION)
            }
        }
        for (perm in perms) {
            runCatching { automation.grantRuntimePermission(pkg, perm) }
        }
    }

    /** Marks first-run terms & tutorial completed so fresh installs do not block hardware tests. */
    fun preAcceptOnboarding(context: Context = targetContext()) {
        context.getSharedPreferences(OnboardingPrefsKeys.PREFS_NAME, Context.MODE_PRIVATE)
            .edit()
            .putBoolean(OnboardingPrefsKeys.TERMS_ACCEPTED, true)
            .putBoolean(OnboardingPrefsKeys.TUTORIAL_SEEN, true)
            .commit()
    }

    /** Resets opt-in guidance toggles to clean production defaults before/after each test. */
    fun resetGuidancePrefs(context: Context = targetContext()) {
        context.getSharedPreferences("kanizu_guidance_prefs", Context.MODE_PRIVATE)
            .edit()
            .putBoolean("show_demo_controls", false)
            .putBoolean("live_sensors_enabled", false)
            .putBoolean("trip_recording_enabled", false)
            .putBoolean("haptics_enabled", true)
            .putBoolean("prepare_haptics", false)
            .commit()
    }

    /** Dismisses onboarding modals via UI if they happen to appear on screen. */
    fun dismissOnboardingIfShown(rule: ComposeTestRule) {
        if (rule.onAllNodesWithTag("consent.agree").fetchSemanticsNodes().isNotEmpty()) {
            rule.onNodeWithTag("consent.agree").performClick()
            rule.waitForIdle()
        }
        if (rule.onAllNodesWithTag("tutorial.skip").fetchSemanticsNodes().isNotEmpty()) {
            rule.onNodeWithTag("tutorial.skip").performClick()
            rule.waitForIdle()
        }
    }

    fun viewModelOf(activity: MainActivity): StationViewModel =
        ViewModelProvider(activity)[StationViewModel::class.java]

    /** Waits deterministically until a station is loaded and the real wgpu map host produced a frame. */
    fun waitForStationReady(
        rule: ComposeTestRule,
        activityProvider: () -> MainActivity,
        timeoutMs: Long = DEFAULT_TIMEOUT_MS,
    ): Pair<StationViewModel, StationController> {
        dismissOnboardingIfShown(rule)
        rule.waitUntil(timeoutMillis = timeoutMs) {
            val act = activityProvider()
            val vm = viewModelOf(act)
            val ctrl = vm.controller.value
            val loaded = ctrl != null && ctrl.state.value.station != null && !vm.loading.value
            val hasFrame = vm.mapHost.frames.value != null
            loaded && hasFrame
        }
        val vm = viewModelOf(activityProvider())
        val ctrl = requireNotNull(vm.controller.value) { "StationController was null after waitUntil" }
        return vm to ctrl
    }

    /** Polls [condition] up to [timeoutMs] without brittle fixed sleeps. */
    fun waitUntilCondition(
        timeoutMs: Long = DEFAULT_TIMEOUT_MS,
        pollMs: Long = 20L,
        description: String,
        condition: () -> Boolean,
    ) {
        val deadline = SystemClock.elapsedRealtime() + timeoutMs
        while (SystemClock.elapsedRealtime() < deadline) {
            if (condition()) return
            SystemClock.sleep(pollMs)
        }
        if (!condition()) {
            throw AssertionError("Timed out after ${timeoutMs}ms waiting for: $description")
        }
    }

    fun findMapSurfaceView(activity: Activity): MapSurfaceView? {
        var found: MapSurfaceView? = null
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            found = findViewOfType(activity.window.decorView, MapSurfaceView::class.java)
        }
        return found
    }

    /**
     * Checks whether keep-screen-on is active via either Window flags (`FLAG_KEEP_SCREEN_ON`)
     * or any attached view's `keepScreenOn` (which ViewRootImpl propagates to WMS as `FLAG_KEEP_SCREEN_ON`).
     */
    fun isKeepScreenOnActive(activity: Activity): Boolean {
        var active = false
        InstrumentationRegistry.getInstrumentation().runOnMainSync {
            val windowFlag = (activity.window.attributes.flags and WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON) != 0
            active = windowFlag || hasKeepScreenOnInTree(activity.window.decorView)
        }
        return active
    }

    private fun hasKeepScreenOnInTree(view: View): Boolean {
        if (view.keepScreenOn) return true
        if (view is ViewGroup) {
            for (i in 0 until view.childCount) {
                if (hasKeepScreenOnInTree(view.getChildAt(i))) return true
            }
        }
        return false
    }

    private fun <T : View> findViewOfType(root: View, cls: Class<T>): T? {
        if (cls.isInstance(root)) return cls.cast(root)
        if (root is ViewGroup) {
            for (i in 0 until root.childCount) {
                val child = findViewOfType(root.getChildAt(i), cls)
                if (child != null) return child
            }
        }
        return null
    }

    /** Picks a destination POI on another floor than `here` if possible, else the farthest distinct POI. */
    fun pickMultiFloorDestination(controller: StationController): Poi {
        val s = controller.state.value
        val here = s.here
        val pois = s.pois.filter { !it.hidden && it.poiId != s.homePoiId }
        require(pois.isNotEmpty()) { "Station has no routable POIs" }
        val hereLevel = here?.levelId
        val hereX = here?.xyz?.getOrNull(0) ?: 0.0
        val hereY = here?.xyz?.getOrNull(1) ?: 0.0
        val otherFloor = pois.filter { hereLevel != null && it.levelId != hereLevel }
        val pool = if (otherFloor.isNotEmpty()) otherFloor else pois
        return pool.maxByOrNull { p ->
            val x = p.xyz.getOrNull(0) ?: 0.0
            val y = p.xyz.getOrNull(1) ?: 0.0
            hypot(x - hereX, y - hereY)
        } ?: pool.first()
    }

    fun copyBundledFixture(
        context: Context = targetContext(),
        assetName: String = "sample-interchange.knznav",
        outName: String = "hw1-$assetName",
    ): File {
        val out = File(context.cacheDir, outName)
        context.assets.open("fixtures/$assetName").use { input ->
            FileOutputStream(out).use { output -> input.copyTo(output) }
        }
        return out
    }

    fun availablePackages(context: Context = targetContext()): List<PackageEntry> =
        Packages.list(context)

    fun hasNode(rule: ComposeTestRule, matcher: SemanticsMatcher): Boolean =
        rule.onAllNodes(matcher, useUnmergedTree = true).fetchSemanticsNodes().isNotEmpty()

    /** Real-hardware memory snapshot using Android `Debug.MemoryInfo` (`totalPss`) and native heap. */
    data class MemorySnapshot(
        val totalPssKiB: Int,
        val nativePssKiB: Int,
        val nativeHeapBytes: Long,
        val javaHeapBytes: Long,
    ) {
        val totalPssMiB: Double get() = totalPssKiB / 1024.0
        val nativeHeapMiB: Double get() = nativeHeapBytes / (1024.0 * 1024.0)
    }

    fun captureMemory(forceGc: Boolean = false): MemorySnapshot {
        if (forceGc) {
            repeat(2) {
                Runtime.getRuntime().gc()
                SystemClock.sleep(80L)
            }
        }
        val info = Debug.MemoryInfo()
        Debug.getMemoryInfo(info)
        val rt = Runtime.getRuntime()
        return MemorySnapshot(
            totalPssKiB = info.totalPss,
            nativePssKiB = info.nativePss,
            nativeHeapBytes = Debug.getNativeHeapAllocatedSize(),
            javaHeapBytes = rt.totalMemory() - rt.freeMemory(),
        )
    }

    /** Reports structured `[HW-PERF]` metrics to both Logcat and `Instrumentation.sendStatus`. */
    fun reportPerf(testName: String, summary: String, extras: Map<String, String> = emptyMap()) {
        val line = "[HW-PERF] $testName | $summary"
        Log.i(PERF_TAG, line)
        val bundle = Bundle().apply {
            putString("hw_perf_summary", line)
            for ((k, v) in extras) {
                putString("hw_perf_$k", v)
            }
        }
        runCatching { InstrumentationRegistry.getInstrumentation().sendStatus(0, bundle) }
    }

    /** Real hardware `Window.OnFrameMetricsAvailableListener` sampler computing p50/p95/p99 and jank %. */
    class FrameMetricsCollector(private val window: Window) : AutoCloseable {
        data class Stats(
            val count: Int,
            val p50Ms: Double,
            val p95Ms: Double,
            val p99Ms: Double,
            val maxMs: Double,
            val jank16Pct: Double,
            val jank33Pct: Double,
        ) {
            fun formatLine(): String = String.format(
                Locale.US,
                "frames=%d p50=%.2fms p95=%.2fms p99=%.2fms max=%.2fms jank16=%.1f%% jank33=%.1f%%",
                count,
                p50Ms,
                p95Ms,
                p99Ms,
                maxMs,
                jank16Pct,
                jank33Pct,
            )
        }

        private val thread = HandlerThread("hw-frame-metrics").apply { start() }
        private val handler = Handler(thread.looper)
        private val durationsMs = mutableListOf<Double>()
        private val lock = Any()
        private var attached = false

        private val listener = Window.OnFrameMetricsAvailableListener { _, frameMetrics, _ ->
            val totalNs = frameMetrics.getMetric(FrameMetrics.TOTAL_DURATION)
            if (totalNs > 0L) {
                val ms = totalNs / 1_000_000.0
                synchronized(lock) { durationsMs.add(ms) }
            }
        }

        fun start() {
            InstrumentationRegistry.getInstrumentation().runOnMainSync {
                if (!attached) {
                    window.addOnFrameMetricsAvailableListener(listener, handler)
                    attached = true
                }
            }
        }

        fun reset() {
            synchronized(lock) { durationsMs.clear() }
        }

        fun snapshot(): Stats {
            val copy = synchronized(lock) { durationsMs.toDoubleArray() }
            if (copy.isEmpty()) {
                return Stats(0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0)
            }
            copy.sort()
            val n = copy.size
            val jank16 = copy.count { it > 16.67 } * 100.0 / n
            val jank33 = copy.count { it > 33.33 } * 100.0 / n
            return Stats(
                count = n,
                p50Ms = percentile(copy, 0.50),
                p95Ms = percentile(copy, 0.95),
                p99Ms = percentile(copy, 0.99),
                maxMs = copy[n - 1],
                jank16Pct = jank16,
                jank33Pct = jank33,
            )
        }

        override fun close() {
            InstrumentationRegistry.getInstrumentation().runOnMainSync {
                if (attached) {
                    runCatching { window.removeOnFrameMetricsAvailableListener(listener) }
                    attached = false
                }
            }
            thread.quitSafely()
            thread.join(1_000L)
        }

        private fun percentile(sorted: DoubleArray, p: Double): Double {
            val idx = ((sorted.size - 1) * p).toInt().coerceIn(0, sorted.lastIndex)
            return sorted[idx]
        }
    }

    /**
     * Converts station-local `(eastM, northM)` offsets around `(anchorLon, anchorLat)` to WGS84 `(lon, lat)`
     * matching `knz-core`'s local tangent-plane projection.
     */
    fun enuToLonLat(anchorLon: Double, anchorLat: Double, eastM: Double, northM: Double): Pair<Double, Double> {
        val a = 6_378_137.0
        val e2 = 0.006_694_379_990_141_32
        val latRad = Math.toRadians(anchorLat)
        val sinLat = sin(latRad)
        val cosLat = cos(latRad)
        val w = sqrt(1.0 - e2 * sinLat * sinLat)
        val meridional = a * (1.0 - e2) / (w * w * w)
        val normal = a / w
        val metersPerDegLon = normal * cosLat * Math.PI / 180.0
        val metersPerDegLat = meridional * Math.PI / 180.0
        return (anchorLon + eastM / metersPerDegLon) to (anchorLat + northM / metersPerDegLat)
    }

    /**
     * Produces a cryptographically valid copy of the bundled synthetic `sample-interchange.knznav`
     * with the South-West Entrance edge (`100 <-> 101`, `poi-entrance-sw`) marked `"indoor": false`
     * so `WeakSignalResilienceTest` can exercise crisp `< 8 m` outdoor street-exit `gnss_outdoor`
     * re-acquisition through both `KnzSession` and `KnzMap` while preserving all real meshes & IMDF.
     */
    fun buildOutdoorExitVariantOfBundledFixture(context: Context, dir: File): File {
        dir.mkdirs()
        val src = copyBundledFixture(context, outName = "hw1-src-outdoor.knznav")
        val outFile = File(dir, "synthetic-outdoor-exit.knznav")
        try {
            val entriesData = linkedMapOf<String, Pair<Int, ByteArray>>()
            ZipFile(src).use { zip ->
                val enumEntries = zip.entries()
                while (enumEntries.hasMoreElements()) {
                    val entry = enumEntries.nextElement()
                    val bytes = zip.getInputStream(entry).use { it.readBytes() }
                    entriesData[entry.name] = entry.method to bytes
                }
            }

            // Flip entrance edge (100 <-> 101) to `indoor: false` in network/graph.json.
            val graphBytes = requireNotNull(entriesData["network/graph.json"]?.second) {
                "bundled fixture missing network/graph.json"
            }
            val graphObj = KnzJson.parseToJsonElement(graphBytes.decodeToString()).jsonObject
            val patchedEdges = buildJsonArray {
                for (edgeEl in graphObj["edges"]!!.jsonArray) {
                    val e = edgeEl.jsonObject
                    val fromId = e["from"]?.jsonPrimitive?.int
                    val toId = e["to"]?.jsonPrimitive?.int
                    val isEntranceEdge = (fromId == 100 && toId == 101) || (fromId == 101 && toId == 100)
                    if (isEntranceEdge) {
                        add(
                            JsonObject(
                                e.toMutableMap().apply {
                                    put("indoor", JsonPrimitive(false))
                                },
                            ),
                        )
                    } else {
                        add(e)
                    }
                }
            }
            val patchedGraph = JsonObject(
                graphObj.toMutableMap().apply {
                    put("edges", patchedEdges)
                },
            ).toString().encodeToByteArray()
            entriesData["network/graph.json"] = ZipEntry.DEFLATED to patchedGraph

            // Recompute manifest checksums + content_hash for Verify.Full compliance.
            val manifestBytes = requireNotNull(entriesData["manifest.json"]?.second) {
                "bundled fixture missing manifest.json"
            }
            val manifestObj = KnzJson.parseToJsonElement(manifestBytes.decodeToString()).jsonObject
            val checksums = TreeMap<String, String>()
            for ((name, pair) in entriesData) {
                if (name == "manifest.json") continue
                checksums[name] = sha256Tag(pair.second)
            }
            val canonical = buildString {
                for ((path, sum) in checksums) {
                    append(path).append(':').append(sum).append('\n')
                }
            }
            val contentHash = sha256Tag(canonical.encodeToByteArray())
            val patchedManifest = JsonObject(
                manifestObj.toMutableMap().apply {
                    put(
                        "checksums",
                        buildJsonObject {
                            for ((k, v) in checksums) put(k, v)
                        },
                    )
                    put("content_hash", JsonPrimitive(contentHash))
                },
            ).toString().encodeToByteArray()
            entriesData["manifest.json"] = ZipEntry.DEFLATED to patchedManifest

            val countingOut = CountingOutputStream(FileOutputStream(outFile))
            ZipOutputStream(countingOut).use { zos ->
                // Write manifest first, then all remaining members preserving 64-byte aligned STORED entries
                // (required by knznav v1.2 zero-copy mmap loader).
                val orderedKeys = listOf("manifest.json") + entriesData.keys.filter { it != "manifest.json" }
                for (name in orderedKeys) {
                    val (method, bytes) = entriesData[name] ?: continue
                    val entry = ZipEntry(name).apply {
                        if (method == ZipEntry.STORED) {
                            zos.flush()
                            val nameUtf8 = name.encodeToByteArray()
                            val unpadded = countingOut.written + 30L + nameUtf8.size.toLong()
                            val rem = ((64L - (unpadded % 64L)) % 64L).toInt()
                            // Use 0 or a spec-compliant >= 4-byte ZIP extra TLV block (0x4B5A) so
                            // ZipEntry.setExtra never trips on 1..3-byte stubs on any Android version.
                            val pad = if (rem in 1..3) rem + 64 else rem
                            if (pad > 0) {
                                val extraBuf = ByteArray(pad)
                                val dataLen = pad - 4
                                extraBuf[0] = 0x5A.toByte()
                                extraBuf[1] = 0x4B.toByte()
                                extraBuf[2] = (dataLen and 0xFF).toByte()
                                extraBuf[3] = ((dataLen ushr 8) and 0xFF).toByte()
                                extra = extraBuf
                            }
                            this.method = ZipEntry.STORED
                            size = bytes.size.toLong()
                            compressedSize = bytes.size.toLong()
                            val crc = CRC32().apply { update(bytes) }
                            this.crc = crc.value
                        } else {
                            this.method = ZipEntry.DEFLATED
                        }
                    }
                    zos.putNextEntry(entry)
                    if (method == ZipEntry.STORED) {
                        zos.flush()
                        check(countingOut.written % 64L == 0L) {
                            "STORED entry $name misaligned at offset ${countingOut.written}"
                        }
                    }
                    zos.write(bytes)
                    zos.closeEntry()
                }
            }
            return outFile
        } finally {
            src.delete()
        }
    }

    private class CountingOutputStream(out: OutputStream) : FilterOutputStream(out) {
        var written: Long = 0L
            private set

        override fun write(b: Int) {
            out.write(b)
            written += 1L
        }

        override fun write(b: ByteArray, off: Int, len: Int) {
            out.write(b, off, len)
            written += len.toLong()
        }
    }

    private fun sha256Tag(bytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(bytes)
        return "sha256:" + digest.joinToString("") { "%02x".format(it) }
    }
}
