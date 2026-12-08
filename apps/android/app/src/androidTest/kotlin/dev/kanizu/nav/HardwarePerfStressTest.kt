package dev.kanizu.nav

import android.os.SystemClock
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.state.CutawayMode
import dev.kanizu.nav.state.Phase
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.util.Locale
import kotlin.math.PI
import kotlin.math.sin

/**
 * Real-hardware UI & 3D performance stress suite measuring genuine device frame timings
 * via `Window.OnFrameMetricsAvailableListener` (`p50`/`p95`/`p99`, jank % `> 16.67 ms` & `> 33.33 ms`)
 * and real memory via `Debug.MemoryInfo` (`totalPss`) + `Debug.getNativeHeapAllocatedSize()`:
 *
 * 1. Rapid Menu / Mode / Floor / Theme churn (`25x`).
 * 2. Sustained `>= 5 s` 3D orbit / pitch / pinch-zoom torture test + idle settle verification.
 * 3. Rapid multi-station switch (`>= 6` reloads) memory-leak bound verification.
 */
@RunWith(AndroidJUnit4::class)
class HardwarePerfStressTest {
    @get:Rule
    val rule = createEmptyComposeRule()

    private val instrumentation get() = InstrumentationRegistry.getInstrumentation()
    private val context get() = HardwareTestSupport.targetContext()

    @Before
    fun setUp() {
        HardwareTestSupport.grantOptionalRuntimePermissions(context)
        HardwareTestSupport.preAcceptOnboarding(context)
        HardwareTestSupport.resetGuidancePrefs(context)
    }

    @After
    fun tearDown() {
        HardwareTestSupport.resetGuidancePrefs(context)
    }

    private fun currentActivity(scenario: ActivityScenario<MainActivity>): MainActivity {
        lateinit var ref: MainActivity
        scenario.onActivity { ref = it }
        return ref
    }

    @Test
    fun rapid_menu_mode_floor_theme_and_sheet_churn_25x() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            val (vm, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            val activity = currentActivity(scenario)
            val floors = controller.state.value.station?.floors.orEmpty()
            val dest = HardwareTestSupport.pickMultiFloorDestination(controller)
            val lang = controller.state.value.lang
            val menuLabel = Str.menu.get(lang)
            val doneLabel = Str.done.get(lang)

            val memBefore = HardwareTestSupport.captureMemory(forceGc = true)
            HardwareTestSupport.FrameMetricsCollector(activity.window).use { metrics ->
                metrics.start()
                try {
                    for (i in 0 until CHURN_ITERATIONS) {
                        val floorIdx = if (floors.isNotEmpty()) i % floors.size else 0
                        val scheme = if (i % 2 == 0) "dark" else "light"
                        instrumentation.runOnMainSync {
                            when (i % 4) {
                                0 -> controller.setMapMode(false)
                                1 -> {
                                    controller.setMapMode(true)
                                    controller.setCutawayMode(CutawayMode.SingleFloor)
                                }
                                2 -> {
                                    controller.setMapMode(true)
                                    controller.setCutawayMode(CutawayMode.Stack)
                                }
                                else -> {
                                    controller.setMapMode(true)
                                    controller.map?.call("map.set_cutaway_mode", """{"mode":"stack_ghost"}""")
                                }
                            }
                            if (floors.size > 1) controller.setFloor(floorIdx)
                            vm.setTheme(scheme)
                            // Cycle Search -> Preview -> Browse sheets rapidly.
                            when (i % 3) {
                                0 -> {
                                    controller.openSearch()
                                    controller.setQuery("a")
                                    controller.back()
                                }
                                1 -> {
                                    controller.directions(dest)
                                    controller.back()
                                    controller.back()
                                }
                                else -> {
                                    controller.selectPoi(dest.poiId)
                                    controller.back()
                                }
                            }
                            vm.mapHost.requestRender()
                        }

                        // Open and dismiss the real ModalBottomSheet Settings menu every 5th cycle.
                        if (i % 5 == 0 && HardwareTestSupport.hasNode(rule, hasContentDescription(menuLabel))) {
                            rule.onNodeWithContentDescription(menuLabel).performClick()
                            rule.waitUntil(timeoutMillis = 5_000L) {
                                rule.onAllNodesWithTag("about.appVersion").fetchSemanticsNodes().isNotEmpty()
                            }
                            rule.onNodeWithText(doneLabel).performClick()
                            rule.waitUntil(timeoutMillis = 5_000L) {
                                rule.onAllNodesWithTag("about.appVersion").fetchSemanticsNodes().isEmpty()
                            }
                        } else {
                            SystemClock.sleep(25L)
                        }

                        assertNull("iteration $i must not raise GPU/map error", vm.error.value)
                        assertTrue(
                            "iteration $i must not hit SURFACE_LOST",
                            vm.mapHost.frames.value?.surfaceStatus != MapFrame.SURFACE_LOST,
                        )
                    }
                } finally {
                    instrumentation.runOnMainSync {
                        while (controller.state.value.phase != Phase.Browse) {
                            if (!controller.back()) break
                        }
                        controller.setCutawayMode(CutawayMode.SingleFloor)
                        controller.setMapMode(false)
                        vm.setTheme("light")
                    }
                }

                val frameStats = metrics.snapshot()
                val memAfter = HardwareTestSupport.captureMemory(forceGc = true)
                val pssDeltaMiB = memAfter.totalPssMiB - memBefore.totalPssMiB
                val nativeDeltaMiB = memAfter.nativeHeapMiB - memBefore.nativeHeapMiB

                HardwareTestSupport.reportPerf(
                    testName = "churn_25x",
                    summary = String.format(
                        Locale.US,
                        "%s | pss=%.1f->%.1fMiB (delta=%+.1fMiB) native=%.1f->%.1fMiB (delta=%+.1fMiB)",
                        frameStats.formatLine(),
                        memBefore.totalPssMiB,
                        memAfter.totalPssMiB,
                        pssDeltaMiB,
                        memBefore.nativeHeapMiB,
                        memAfter.nativeHeapMiB,
                        nativeDeltaMiB,
                    ),
                    extras = mapOf(
                        "churn_p50_ms" to "%.2f".format(Locale.US, frameStats.p50Ms),
                        "churn_p95_ms" to "%.2f".format(Locale.US, frameStats.p95Ms),
                        "churn_p99_ms" to "%.2f".format(Locale.US, frameStats.p99Ms),
                        "churn_jank16_pct" to "%.1f".format(Locale.US, frameStats.jank16Pct),
                        "churn_jank33_pct" to "%.1f".format(Locale.US, frameStats.jank33Pct),
                        "churn_pss_delta_mib" to "%.1f".format(Locale.US, pssDeltaMiB),
                        "churn_native_delta_mib" to "%.1f".format(Locale.US, nativeDeltaMiB),
                    ),
                )

                assertNull("churn must end with 0 GPU errors", vm.error.value)
                assertTrue(
                    "PSS growth (${"%.1f".format(Locale.US, pssDeltaMiB)} MiB) must stay < $MAX_CHURN_MEM_DELTA_MIB MiB",
                    pssDeltaMiB < MAX_CHURN_MEM_DELTA_MIB,
                )
                assertTrue(
                    "native heap growth (${"%.1f".format(Locale.US, nativeDeltaMiB)} MiB) must stay < $MAX_CHURN_MEM_DELTA_MIB MiB",
                    nativeDeltaMiB < MAX_CHURN_MEM_DELTA_MIB,
                )
            }
        }
    }

    @Test
    fun sustained_3d_orbit_pitch_pinch_zoom_torture_and_idle_settle() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            val (vm, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            val activity = currentActivity(scenario)
            val surfaceView = requireNotNull(HardwareTestSupport.findMapSurfaceView(activity))

            // Switch to 3D oblique Stack mode to stress buildings, sightline ducking, and 2x DPR.
            instrumentation.runOnMainSync {
                controller.setMapMode(true)
                controller.setCutawayMode(CutawayMode.Stack)
                vm.mapHost.requestRender()
            }
            rule.waitUntil(timeoutMillis = 10_000L) {
                vm.mapHost.frames.value?.viewMode == MapFrame.VIEW_OBLIQUE_3D
            }

            var cxPt = 200f
            var cyPt = 400f
            instrumentation.runOnMainSync {
                val d = activity.resources.displayMetrics.density.coerceAtLeast(1f)
                cxPt = (surfaceView.width / d) * 0.5f
                cyPt = (surfaceView.height / d) * 0.5f
            }

            HardwareTestSupport.FrameMetricsCollector(activity.window).use { metrics ->
                metrics.start()
                val startMs = SystemClock.elapsedRealtime()
                var steps = 0
                var gpuFrameEmissions = 0
                var lastFrameRef = vm.mapHost.frames.value

                while (SystemClock.elapsedRealtime() - startMs < ORBIT_TORTURE_DURATION_MS) {
                    val phase = steps * 0.12
                    val dAzimuth = (2.0 * PI / 90.0).toFloat() // ~4 deg/step => multiple full 360° orbits
                    val dTilt = (sin(phase) * 0.015).toFloat()
                    val zoom = (1.0 + sin(phase * 1.3) * 0.025).toFloat()
                    val panDx = (sin(phase * 0.7) * 2.0).toFloat()
                    val panDy = (sin(phase * 0.5) * 1.5).toFloat()

                    instrumentation.runOnMainSync {
                        vm.mapHost.gesture(cxPt, cyPt, panDx, panDy, zoom, dAzimuth, dTilt)
                    }
                    val cur = vm.mapHost.frames.value
                    if (cur !== lastFrameRef) {
                        gpuFrameEmissions++
                        lastFrameRef = cur
                    }
                    assertNull("3D torture must have 0 GPU errors (step=$steps)", vm.error.value)
                    assertTrue(
                        "3D torture must not lose surface (step=$steps)",
                        cur?.surfaceStatus != MapFrame.SURFACE_LOST,
                    )
                    steps++
                    SystemClock.sleep(16L)
                }

                instrumentation.runOnMainSync { vm.mapHost.endTiltGesture() }
                val elapsedMs = SystemClock.elapsedRealtime() - startMs
                val frameStats = metrics.snapshot()

                HardwareTestSupport.reportPerf(
                    testName = "orbit_3d_torture",
                    summary = String.format(
                        Locale.US,
                        "duration=%dms gestureSteps=%d gpuUpdates=%d | %s",
                        elapsedMs,
                        steps,
                        gpuFrameEmissions,
                        frameStats.formatLine(),
                    ),
                    extras = mapOf(
                        "orbit_duration_ms" to elapsedMs.toString(),
                        "orbit_steps" to steps.toString(),
                        "orbit_gpu_updates" to gpuFrameEmissions.toString(),
                        "orbit_p50_ms" to "%.2f".format(Locale.US, frameStats.p50Ms),
                        "orbit_p95_ms" to "%.2f".format(Locale.US, frameStats.p95Ms),
                        "orbit_p99_ms" to "%.2f".format(Locale.US, frameStats.p99Ms),
                        "orbit_jank16_pct" to "%.1f".format(Locale.US, frameStats.jank16Pct),
                        "orbit_jank33_pct" to "%.1f".format(Locale.US, frameStats.jank33Pct),
                    ),
                )

                assertTrue("3D torture must run >= 5000 ms (ran ${elapsedMs}ms)", elapsedMs >= 5_000L)
                assertTrue("3D torture must deliver gesture steps ($steps)", steps >= 150)
                assertTrue("3D torture must emit live GPU frames ($gpuFrameEmissions)", gpuFrameEmissions > 0)
                if (frameStats.count > 0) {
                    assertTrue(
                        "3D torture p95 frame time (${frameStats.p95Ms}ms) must stay responsive (< 100ms)",
                        frameStats.p95Ms < 100.0,
                    )
                }

                // Stop input and assert idle settle back to PACING_IDLE + Unchanged skip (`SURFACE_SKIPPED`).
                rule.waitUntil(timeoutMillis = 20_000L) {
                    val f = vm.mapHost.frames.value
                    f != null && f.loadStage == MapFrame.LOAD_STAGE_COMPLETE && f.pacing == MapFrame.PACING_IDLE
                }
                vm.mapHost.requestRender()
                rule.waitUntil(timeoutMillis = 5_000L) {
                    val f = vm.mapHost.frames.value
                    f != null && f.pacing == MapFrame.PACING_IDLE && f.surfaceStatus == MapFrame.SURFACE_SKIPPED
                }
                assertEquals(MapFrame.PACING_IDLE, vm.mapHost.frames.value?.pacing)
            }
        }
    }

    private fun openPackageAndWait(vm: StationViewModel, target: dev.kanizu.nav.ui.PackageEntry, label: String) {
        val prevController = vm.controller.value
        instrumentation.runOnMainSync { vm.open(target) }
        rule.waitUntil(timeoutMillis = STATION_SWITCH_TIMEOUT_MS) {
            val c = vm.controller.value
            c != null &&
                c !== prevController &&
                !vm.loading.value &&
                c.state.value.station != null &&
                vm.mapHost.frames.value != null
        }
        assertNull("$label (${target.title}) must have 0 errors", vm.error.value)
        assertTrue(
            "$label (${target.title}) must render cleanly",
            vm.mapHost.frames.value?.surfaceStatus != MapFrame.SURFACE_LOST,
        )
    }

    @Test
    fun rapid_multi_station_switch_memory_leak_check() {
        ActivityScenario.launch(MainActivity::class.java).use { scenario ->
            val (vm, _) = HardwareTestSupport.waitForStationReady(
                rule,
                { currentActivity(scenario) },
                timeoutMs = STATION_SWITCH_TIMEOUT_MS,
            )
            val entries = vm.packages.value.ifEmpty { HardwareTestSupport.availablePackages(context) }
            assertTrue("at least 1 bundled/sideloaded package must be available", entries.isNotEmpty())

            // Full 1-pass warmup across all available packages returning to entries[0] so shader,
            // allocator, and large-station caches are warm and baseline/final measure the same station.
            for (idx in 1 until entries.size) {
                openPackageAndWait(vm, entries[idx], "warmup[$idx]")
            }
            openPackageAndWait(vm, entries[0], "warmup-return[0]")
            val memBaseline = HardwareTestSupport.captureMemory(forceGc = true)
            val pssSeries = mutableListOf<Double>()

            for (round in 0 until STATION_SWITCH_COUNT) {
                val target = entries[(round + 1) % entries.size]
                openPackageAndWait(vm, target, "switch[$round]")
                pssSeries.add(HardwareTestSupport.captureMemory(forceGc = false).totalPssMiB)
            }

            // Return to entries[0] so memFinal is compared against the exact same steady-state station.
            if (vm.current.value != entries[0]) {
                openPackageAndWait(vm, entries[0], "final-return[0]")
            }

            val memFinal = HardwareTestSupport.captureMemory(forceGc = true)
            val pssDeltaMiB = memFinal.totalPssMiB - memBaseline.totalPssMiB
            val nativeDeltaMiB = memFinal.nativeHeapMiB - memBaseline.nativeHeapMiB

            HardwareTestSupport.reportPerf(
                testName = "station_switch_${STATION_SWITCH_COUNT}x",
                summary = String.format(
                    Locale.US,
                    "packages=%d switches=%d | pss=%.1f->%.1fMiB (delta=%+.1fMiB) native=%.1f->%.1fMiB (delta=%+.1fMiB)",
                    entries.size,
                    STATION_SWITCH_COUNT,
                    memBaseline.totalPssMiB,
                    memFinal.totalPssMiB,
                    pssDeltaMiB,
                    memBaseline.nativeHeapMiB,
                    memFinal.nativeHeapMiB,
                    nativeDeltaMiB,
                ),
                extras = mapOf(
                    "switch_count" to STATION_SWITCH_COUNT.toString(),
                    "switch_packages" to entries.size.toString(),
                    "switch_pss_delta_mib" to "%.1f".format(Locale.US, pssDeltaMiB),
                    "switch_native_delta_mib" to "%.1f".format(Locale.US, nativeDeltaMiB),
                ),
            )

            assertTrue(
                "PSS delta after $STATION_SWITCH_COUNT switches (${"%.1f".format(Locale.US, pssDeltaMiB)} MiB) must stay < $MAX_SWITCH_MEM_DELTA_MIB MiB",
                pssDeltaMiB < MAX_SWITCH_MEM_DELTA_MIB,
            )
            assertTrue(
                "native heap delta after $STATION_SWITCH_COUNT switches (${"%.1f".format(Locale.US, nativeDeltaMiB)} MiB) must stay < $MAX_SWITCH_MEM_DELTA_MIB MiB",
                nativeDeltaMiB < MAX_SWITCH_MEM_DELTA_MIB,
            )
        }
    }

    private companion object {
        const val CHURN_ITERATIONS = 25
        const val ORBIT_TORTURE_DURATION_MS = 5_500L
        const val STATION_SWITCH_COUNT = 6
        const val STATION_SWITCH_TIMEOUT_MS = 30_000L
        const val MAX_CHURN_MEM_DELTA_MIB = 80.0
        const val MAX_SWITCH_MEM_DELTA_MIB = 80.0
    }
}
