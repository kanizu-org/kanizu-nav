package dev.kanizu.nav

import android.content.Intent
import android.net.Uri
import android.os.SystemClock
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.hasContentDescription
import androidx.compose.ui.test.hasTestTag
import androidx.compose.ui.test.junit4.v2.createEmptyComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.test.swipe
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.guidance.GuidanceHaptics
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.map.ThermalLadder
import dev.kanizu.nav.sensors.FieldTraceRecorder
import dev.kanizu.nav.sensors.LiveSensorCollector
import dev.kanizu.nav.sensors.SensorCollectorListener
import dev.kanizu.nav.state.CutawayMode
import dev.kanizu.nav.state.Phase
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.FileOutputStream
import java.util.UUID
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * End-to-end real-hardware Android instrumentation suite exercising every shipped feature
 * against the live `wgpu` surface, real Android `Vibrator`, real `SensorManager`, real
 * `Window` flags, real filesystem `SideloadStore` / `FieldTraceRecorder`, and Compose UI:
 *
 * - PR-O1: GPU lifecycle (`pause -> resume`, `recreate`), `<= 2.0x` DPR cap, cruise / `Unchanged`
 *   idle skip, and atomic `SideloadStore` install + rollback + `rejectedStamp`.
 * - PR-BG1 / BG1b / BG1c: Light & Dark themes across 2D, 3D oblique, Stack, StackGhost,
 *   SingleFloor, and Active Nav on the live `wgpu` surface.
 * - PR-UX1: Clean Demo Walk UI (scrubber hidden by default, enabled via `menu.showDemoControls`),
 *   keep-screen-on during Active Nav, non-destructive Back + 5 s Undo restore, and TalkBack semantics.
 * - PR-UX2: Directional haptic vocabulary on real `Vibrator` + Settings Left/Right feel-test chips.
 * - PR-A28-1 / A28-2: Real `LiveSensorCollector` start/stop, `knznav://` & `stanavi://` deep-link
 *   handling, and `ManualPeek` floor inspection + return to active floor.
 * - PR-FT1: Field Trace Recorder JSONL telemetry + HUD pill (`REC MM:SS.t`, `Mark` x2, `footer`).
 */
@RunWith(AndroidJUnit4::class)
class HardwareFeatureSuiteTest {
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

    private fun launchMain(): ActivityScenario<MainActivity> =
        ActivityScenario.launch(MainActivity::class.java)

    private fun currentActivity(scenario: ActivityScenario<MainActivity>): MainActivity {
        lateinit var ref: MainActivity
        scenario.onActivity { ref = it }
        return ref
    }

    private fun openMenu(controller: dev.kanizu.nav.state.StationController) {
        val lang = controller.state.value.lang
        val menuLabel = Str.menu.get(lang)
        rule.waitUntil(timeoutMillis = HardwareTestSupport.DEFAULT_TIMEOUT_MS) {
            HardwareTestSupport.hasNode(rule, hasContentDescription(menuLabel))
        }
        rule.onNodeWithContentDescription(menuLabel).performClick()
        rule.waitUntil(timeoutMillis = 10_000L) {
            rule.onAllNodesWithTag("about.appVersion").fetchSemanticsNodes().isNotEmpty()
        }
        // Explicitly drag the ModalBottomSheet header far upward in window coordinates so Material 3
        // settles to Expanded (rather than snapping back to PartiallyExpanded and clipping lower rows).
        rule.onNodeWithText(Str.appName.get(lang)).performTouchInput {
            swipe(
                start = center,
                end = Offset(centerX, centerY - 1200f),
                durationMillis = 150L,
            )
        }
        rule.waitForIdle()
    }

    private fun closeMenu(controller: dev.kanizu.nav.state.StationController) {
        val doneLabel = Str.done.get(controller.state.value.lang)
        rule.onNodeWithText(doneLabel).performClick()
        rule.waitUntil(timeoutMillis = 10_000L) {
            rule.onAllNodesWithTag("about.appVersion").fetchSemanticsNodes().isEmpty()
        }
    }

    // ── 1. PR-O1: GPU Lifecycle, <= 2x DPR Cap, Idle/Unchanged Skip, SideloadStore ──

    @Test
    fun pr_o1_gpu_lifecycle_dpr_cap_idle_unchanged_skip_and_recreate() {
        launchMain().use { scenario ->
            val (vm, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            assertNull("initial GPU load must have 0 fatal errors", vm.error.value)
            val firstFrame = requireNotNull(vm.mapHost.frames.value)
            assertTrue(
                "live wgpu surface must render cleanly (got status=${firstFrame.surfaceStatus})",
                firstFrame.surfaceStatus != MapFrame.SURFACE_LOST,
            )

            // Verify Gem #8 <= 2.0x DPR cap on live SurfaceView backing store.
            assertTrue(
                "renderScaleCap (${vm.mapHost.renderScaleCap}) must be <= ${ThermalLadder.NATIVE_SCALE_CAP}",
                vm.mapHost.renderScaleCap <= ThermalLadder.NATIVE_SCALE_CAP + 1e-4f,
            )
            val activity = currentActivity(scenario)
            val surfaceView = requireNotNull(HardwareTestSupport.findMapSurfaceView(activity)) {
                "MapSurfaceView must be attached in MainActivity"
            }
            var surfaceW = 0
            var viewW = 0
            var density = 1f
            instrumentation.runOnMainSync {
                surfaceW = surfaceView.holder.surfaceFrame.width()
                viewW = surfaceView.width
                density = activity.resources.displayMetrics.density
            }
            assertTrue("MapSurfaceView must have non-zero layout width ($viewW)", viewW > 0)
            if (surfaceW > 0) {
                val effectiveDpr = (surfaceW.toFloat() / viewW.toFloat()) * density
                assertTrue(
                    "effective native render scale ($effectiveDpr) must obey <= 2.0x cap (density=$density, surfaceW=$surfaceW, viewW=$viewW)",
                    effectiveDpr <= ThermalLadder.NATIVE_SCALE_CAP + 0.08f,
                )
            }

            // Wait for progressive 3D load and animations to settle to PACING_IDLE, then trigger a
            // no-op requestRender and verify zero runaway redraws + Unchanged skip (`SURFACE_SKIPPED`).
            rule.waitUntil(timeoutMillis = 20_000L) {
                val f = vm.mapHost.frames.value
                f != null && f.loadStage == MapFrame.LOAD_STAGE_COMPLETE && f.pacing == MapFrame.PACING_IDLE
            }
            vm.mapHost.requestRender()
            rule.waitUntil(timeoutMillis = 5_000L) {
                val f = vm.mapHost.frames.value
                f != null && f.pacing == MapFrame.PACING_IDLE && f.surfaceStatus == MapFrame.SURFACE_SKIPPED
            }
            // Confirm no runaway continuous redraws while idle over 600 ms.
            val settledFrame = vm.mapHost.frames.value
            SystemClock.sleep(600L)
            val afterIdle = vm.mapHost.frames.value
            assertEquals("idle pacing must remain PACING_IDLE", MapFrame.PACING_IDLE, afterIdle?.pacing)
            assertEquals("idle frame state must not churn continuously", settledFrame?.surfaceStatus, afterIdle?.surfaceStatus)

            // Activity pause -> resume recovery: toggle 2D/3D after resume to prove fresh post-resume rendering
            // (not merely observing stale pre-pause `frames.value`).
            val modeBeforePause = vm.mapHost.frames.value?.viewMode ?: MapFrame.VIEW_PLAN_2D
            val toggledAfterResume = modeBeforePause != MapFrame.VIEW_OBLIQUE_3D
            val expectedResumeMode = if (toggledAfterResume) MapFrame.VIEW_OBLIQUE_3D else MapFrame.VIEW_PLAN_2D
            scenario.moveToState(Lifecycle.State.STARTED)
            scenario.moveToState(Lifecycle.State.RESUMED)
            instrumentation.runOnMainSync { controller.setMapMode(toggledAfterResume) }
            rule.waitUntil(timeoutMillis = 10_000L) {
                val f = vm.mapHost.frames.value
                vm.error.value == null &&
                    f != null &&
                    f.viewMode == expectedResumeMode &&
                    f.surfaceStatus != MapFrame.SURFACE_LOST
            }

            // Full Activity recreate() recovery (surface destroy + new ANativeWindow attach):
            // verify a fresh MapSurfaceView instance AND a freshly rendered mode change.
            scenario.recreate()
            val (vmAfterRecreate, ctrlAfterRecreate) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            assertNull("recreate() must recover with 0 GPU errors", vmAfterRecreate.error.value)
            val recreatedSurface = requireNotNull(HardwareTestSupport.findMapSurfaceView(currentActivity(scenario))) {
                "recreated MainActivity must attach a fresh MapSurfaceView"
            }
            assertTrue("recreate() must create a fresh MapSurfaceView instance", recreatedSurface !== surfaceView)
            val modeAfterRecreate = vmAfterRecreate.mapHost.frames.value?.viewMode ?: MapFrame.VIEW_PLAN_2D
            val toggleAfterRecreate = modeAfterRecreate != MapFrame.VIEW_OBLIQUE_3D
            val expectedRecreateMode = if (toggleAfterRecreate) MapFrame.VIEW_OBLIQUE_3D else MapFrame.VIEW_PLAN_2D
            instrumentation.runOnMainSync { ctrlAfterRecreate.setMapMode(toggleAfterRecreate) }
            rule.waitUntil(timeoutMillis = 10_000L) {
                val f = vmAfterRecreate.mapHost.frames.value
                vmAfterRecreate.error.value == null &&
                    f != null &&
                    f.viewMode == expectedRecreateMode &&
                    f.surfaceStatus != MapFrame.SURFACE_LOST
            }
        }
    }

    @Test
    fun pr_o1_sideload_store_atomic_install_rollback_and_rejected_stamp() {
        val tempRoot = File(context.cacheDir, "hw1-sideload-${UUID.randomUUID()}")
        try {
            val store = SideloadStore(tempRoot)
            val goodSource = HardwareTestSupport.copyBundledFixture(
                context = context,
                outName = "hw1-sideload-good-${UUID.randomUUID()}.knznav",
            )
            // Build a distinct structurally valid ZIP (has manifest.json) that fails domain opener.
            val badSource = File(tempRoot, "incoming-corrupt.knznav").apply {
                parentFile?.mkdirs()
                ZipOutputStream(FileOutputStream(this)).use { zip ->
                    zip.putNextEntry(ZipEntry("manifest.json"))
                    zip.write("""{"schema_version":"1.1","station_id":"corrupt"}""".encodeToByteArray())
                    zip.closeEntry()
                }
            }
            try {
                val key = "station-hw1.knznav"
                val r1 = store.install(key, goodSource, sourceStamp = "good-v1", nowMs = 1_000L)
                assertFalse(r1.reused)
                assertTrue(r1.file.isFile)
                assertEquals(r1.hash, store.readPointer(key)?.active)

                val r2 = store.install(key, badSource, sourceStamp = "bad-v2", nowMs = 2_000L)
                assertFalse(r2.reused)
                assertEquals(r2.hash, store.readPointer(key)?.active)
                assertEquals(r1.hash, store.readPointer(key)?.previous)

                // Simulate opening the newly staged bad bundle failing -> automatic 1-step rollback.
                val opened = store.openWithRollback(key) { f ->
                    if (f.nameWithoutExtension == r2.hash) {
                        throw IllegalStateException("simulated corrupt bundle open failure")
                    }
                    f.nameWithoutExtension
                }
                assertTrue("openWithRollback must roll back to previous healthy bundle", opened.rolledBack)
                assertEquals(r1.hash, opened.hash)
                assertEquals(r1.hash, opened.value)

                val pointerAfterRollback = requireNotNull(store.readPointer(key))
                assertEquals(r1.hash, pointerAfterRollback.active)
                assertNull(pointerAfterRollback.previous)
                assertEquals("bad-v2", pointerAfterRollback.rejectedStamp)

                // Re-installing the exact same rejected stamp must reuse healthy bundle instead of thrashing.
                val retrySameBad = store.install(key, badSource, sourceStamp = "bad-v2", nowMs = 3_000L)
                assertTrue("rejectedStamp must short-circuit reinstall of known-bad source", retrySameBad.reused)
                assertEquals(r1.hash, retrySameBad.hash)

                // Deferred GC deletes unreferenced corrupt bundle while keeping active hash intact.
                val deleted = store.gc(key, inUseHashes = setOf(r1.hash))
                assertTrue("gc must prune unreferenced rolled-back bundle", deleted >= 1)
                assertTrue("active healthy bundle must remain intact after gc", r1.file.isFile)
            } finally {
                goodSource.delete()
            }
        } finally {
            tempRoot.deleteRecursively()
        }
    }

    // ── 2. PR-BG1 / BG1b / BG1c: Light & Dark Themes Across 2D, 3D, Stack, StackGhost, SingleFloor, Active Nav ──

    @Test
    fun pr_bg1_light_and_dark_themes_across_all_2d_3d_cutaway_and_active_nav_modes() {
        launchMain().use { scenario ->
            val (vm, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            val dest = HardwareTestSupport.pickMultiFloorDestination(controller)

            try {
                for (scheme in listOf("light", "dark")) {
                    instrumentation.runOnMainSync { vm.setTheme(scheme) }

                    // 2D plan mode
                    instrumentation.runOnMainSync { controller.setMapMode(false) }
                    rule.waitUntil(timeoutMillis = 10_000L) {
                        val f = vm.mapHost.frames.value
                        f != null && f.viewMode == MapFrame.VIEW_PLAN_2D && f.surfaceStatus != MapFrame.SURFACE_LOST
                    }
                    assertNull("2D ($scheme) must produce 0 GPU errors", vm.error.value)

                    // 3D oblique + SingleFloor
                    instrumentation.runOnMainSync {
                        controller.setMapMode(true)
                        controller.setCutawayMode(CutawayMode.SingleFloor)
                    }
                    rule.waitUntil(timeoutMillis = 10_000L) {
                        val f = vm.mapHost.frames.value
                        f != null && f.viewMode == MapFrame.VIEW_OBLIQUE_3D && f.surfaceStatus != MapFrame.SURFACE_LOST
                    }
                    assertNull("3D SingleFloor ($scheme) must produce 0 GPU errors", vm.error.value)

                    // 3D Stack
                    instrumentation.runOnMainSync {
                        controller.setCutawayMode(CutawayMode.Stack)
                        vm.mapHost.requestRender()
                    }
                    SystemClock.sleep(150L)
                    assertNull("3D Stack ($scheme) must produce 0 GPU errors", vm.error.value)
                    assertTrue(vm.mapHost.frames.value?.surfaceStatus != MapFrame.SURFACE_LOST)

                    // 3D StackGhost (via map.set_cutaway_mode)
                    instrumentation.runOnMainSync {
                        val reply = controller.map?.call("map.set_cutaway_mode", """{"mode":"stack_ghost"}""")
                        assertNotNull("stack_ghost command must succeed", reply)
                        assertTrue("stack_ghost reply must confirm ghost cutaway: $reply", reply!!.contains("ghost"))
                        vm.mapHost.requestRender()
                    }
                    SystemClock.sleep(150L)
                    assertNull("3D StackGhost ($scheme) must produce 0 GPU errors", vm.error.value)
                    assertTrue(vm.mapHost.frames.value?.surfaceStatus != MapFrame.SURFACE_LOST)

                    // Return to SingleFloor + Active Nav
                    instrumentation.runOnMainSync {
                        controller.setCutawayMode(CutawayMode.SingleFloor)
                        controller.directions(dest)
                        controller.startNav()
                        controller.tick(0.5)
                        vm.mapHost.requestRender()
                    }
                    rule.waitUntil(timeoutMillis = 10_000L) {
                        controller.state.value.phase is Phase.Navigating &&
                            vm.mapHost.frames.value?.surfaceStatus != MapFrame.SURFACE_LOST
                    }
                    assertNull("Active Nav ($scheme) must produce 0 GPU errors", vm.error.value)

                    instrumentation.runOnMainSync { controller.endNav() }
                    rule.waitUntil(timeoutMillis = 10_000L) {
                        controller.state.value.phase == Phase.Browse
                    }
                }
            } finally {
                instrumentation.runOnMainSync {
                    if (controller.state.value.phase is Phase.Navigating) controller.endNav()
                    controller.setCutawayMode(CutawayMode.SingleFloor)
                    vm.setTheme("light")
                }
            }
        }
    }

    // ── 3. PR-UX1: Clean Demo Walk UI, Keep-Screen-On, Non-Destructive Back + 5 s Undo, TalkBack Semantics ──

    @Test
    fun pr_ux1_demo_scrubber_wake_lock_non_destructive_back_undo_and_a11y() {
        launchMain().use { scenario ->
            val (_, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            val dest = HardwareTestSupport.pickMultiFloorDestination(controller)

            assertFalse(
                "keepScreenOn must be OFF while browsing before navigation",
                HardwareTestSupport.isKeepScreenOnActive(currentActivity(scenario)),
            )

            // Start Active Nav and pause Demo Walk after initial progress so short routes never
            // auto-arrive mid-test while verifying wake lock, Settings toggles, Back, and Undo.
            instrumentation.runOnMainSync {
                controller.setShowDemoControls(false)
                controller.directions(dest)
                controller.startNav()
                controller.tick(0.5)
                controller.setPlaying(false)
            }
            rule.waitUntil(timeoutMillis = 10_000L) {
                controller.state.value.phase is Phase.Navigating &&
                    rule.onAllNodesWithTag("nav.hud.end").fetchSemanticsNodes().isNotEmpty()
            }

            // Demo scrubber hidden by default.
            rule.onNodeWithTag("nav.demo.controls").assertDoesNotExist()
            rule.onNodeWithTag("nav.demo.scrubber").assertDoesNotExist()

            // Verify keepScreenOn (`FLAG_KEEP_SCREEN_ON`) is active during Active Nav.
            rule.waitUntil(timeoutMillis = 5_000L) {
                HardwareTestSupport.isKeepScreenOnActive(currentActivity(scenario))
            }

            // Verify TalkBack / accessibility semantics nodes on primary guidance & map controls.
            rule.onNodeWithTag("nav.banner").assertIsDisplayed()
            rule.onNodeWithTag("nav.hud.overview").assertIsDisplayed()
            rule.onNodeWithTag("nav.hud.options").assertIsDisplayed()
            rule.onNodeWithTag("nav.hud.end").assertIsDisplayed()
            val hasFloorOrChip = HardwareTestSupport.hasNode(rule, hasTestTag("nav.floorChip")) ||
                HardwareTestSupport.hasNode(rule, hasTestTag("floor-rail"))
            assertTrue("primary floor control must expose semantics node during Active Nav", hasFloorOrChip)
            val hasLocateOrRecenter = HardwareTestSupport.hasNode(rule, hasTestTag("map.locate")) ||
                HardwareTestSupport.hasNode(rule, hasTestTag("map.recenter"))
            assertTrue("primary locate/recenter control must expose semantics node during Active Nav", hasLocateOrRecenter)

            // Enable `menu.showDemoControls` in Settings -> scrubber appears cleanly.
            openMenu(controller)
            rule.onNodeWithTag("menu.showDemoControls").performScrollTo().performClick()
            closeMenu(controller)
            rule.waitUntil(timeoutMillis = 5_000L) {
                rule.onAllNodesWithTag("nav.demo.controls").fetchSemanticsNodes().isNotEmpty()
            }
            rule.onNodeWithTag("nav.demo.controls").assertIsDisplayed()
            rule.onNodeWithTag("nav.demo.scrubber").assertIsDisplayed()

            // Hide demo controls again so the peeked StationSheet action row (`nav.hud.options` /
            // `nav.hud.end`) is not pushed below the fold on shorter displays.
            openMenu(controller)
            rule.onNodeWithTag("menu.showDemoControls").performScrollTo().performClick()
            closeMenu(controller)
            rule.waitUntil(timeoutMillis = 5_000L) {
                rule.onAllNodesWithTag("nav.demo.controls").fetchSemanticsNodes().isEmpty()
            }

            // Non-destructive Back during Active Nav: tapping `nav.hud.options` opens options AND expands
            // `StationSheet`, so Back #1 lowers the sheet, Back #2 closes `optionsOpen`, and Back #3
            // keeps Active Nav alive without finishing the Activity.
            rule.onNodeWithTag("nav.hud.options").performScrollTo().performClick()
            rule.waitUntil(timeoutMillis = 5_000L) {
                (controller.state.value.phase as? Phase.Navigating)?.optionsOpen == true
            }
            // Back #1: lowers expanded StationSheet.
            instrumentation.runOnMainSync {
                currentActivity(scenario).onBackPressedDispatcher.onBackPressed()
            }
            rule.waitForIdle()
            // Back #2: closes nav options panel if still open after sheet lower.
            if ((controller.state.value.phase as? Phase.Navigating)?.optionsOpen == true) {
                instrumentation.runOnMainSync {
                    currentActivity(scenario).onBackPressedDispatcher.onBackPressed()
                }
            }
            rule.waitUntil(timeoutMillis = 5_000L) {
                val p = controller.state.value.phase as? Phase.Navigating
                p != null && !p.optionsOpen
            }
            // Back #3: must be non-destructive (never ends navigation or finishes Activity).
            instrumentation.runOnMainSync {
                currentActivity(scenario).onBackPressedDispatcher.onBackPressed()
            }
            rule.waitForIdle()
            assertTrue("non-destructive Back must keep Active Nav alive", controller.state.value.phase is Phase.Navigating)
            assertFalse("non-destructive Back during Active Nav must not finish MainActivity", currentActivity(scenario).isFinishing)

            // Explicit End clears keepScreenOn and shows 5 s Undo toast; tapping Undo restores Active Nav!
            rule.onNodeWithTag("nav.hud.end").performScrollTo().performClick()
            rule.waitUntil(timeoutMillis = 5_000L) {
                controller.state.value.phase == Phase.Browse &&
                    rule.onAllNodesWithTag("toast.action").fetchSemanticsNodes().isNotEmpty()
            }
            rule.waitUntil(timeoutMillis = 5_000L) {
                !HardwareTestSupport.isKeepScreenOnActive(currentActivity(scenario))
            }
            rule.onNodeWithTag("toast.action").performClick()
            rule.waitUntil(timeoutMillis = 10_000L) {
                controller.state.value.phase is Phase.Navigating &&
                    HardwareTestSupport.isKeepScreenOnActive(currentActivity(scenario))
            }

            // Clean up navigation & restore demo controls default.
            instrumentation.runOnMainSync {
                controller.endNav()
                controller.setShowDemoControls(false)
            }
            rule.waitUntil(timeoutMillis = 5_000L) {
                controller.state.value.phase == Phase.Browse &&
                    !HardwareTestSupport.isKeepScreenOnActive(currentActivity(scenario))
            }
        }
    }

    // ── 4. PR-UX2: Directional Haptic Vocabulary on Real Hardware + Settings Feel-Test Chips ──

    @Test
    fun pr_ux2_directional_haptics_on_real_vibrator_and_settings_feel_chips() {
        val haptics = GuidanceHaptics(context)
        val allCueKinds = listOf(
            "turn_left",
            "turn_right",
            "u_turn",
            "floor_change",
            "arrived",
            "arrival",
            "off_route",
            "wrong_floor",
            "warning",
            "step_free_blocked",
            "tick",
            "double",
            "success",
            "prepare",
            "imminent",
        )
        for (kind in allCueKinds) {
            haptics.pulse(kind)
        }

        launchMain().use { scenario ->
            val (_, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            instrumentation.runOnMainSync { controller.setHapticsEnabled(true) }
            openMenu(controller)
            rule.onNodeWithTag("menu.haptics.testLeft").performScrollTo().assertIsDisplayed().performClick()
            rule.onNodeWithTag("menu.haptics.testRight").performScrollTo().assertIsDisplayed().performClick()
            closeMenu(controller)
        }
    }

    // ── 5. PR-A28-1 / A28-2: Real LiveSensorCollector, Deep-Link Intent, ManualPeek ──

    @Test
    fun pr_a28_live_sensors_deep_link_intents_and_manual_peek() {
        // Real SensorManager registration & clean teardown across 2 cycles (zero crashes/leaks).
        val collector = LiveSensorCollector(
            context = context,
            listener = object : SensorCollectorListener {
                override fun onSensorFlush(payload: JsonObject) = Unit
            },
        )
        try {
            repeat(2) {
                instrumentation.runOnMainSync { collector.start() }
                assertTrue("LiveSensorCollector must report active after start()", collector.isActive)
                SystemClock.sleep(150L)
                instrumentation.runOnMainSync { collector.stop() }
                assertFalse("LiveSensorCollector must report inactive after stop()", collector.isActive)
            }
        } finally {
            instrumentation.runOnMainSync { collector.stop() }
        }

        // Launch MainActivity with valid `knznav://anchor?node=...` deep-link Intent (matching URI_PREFIXES).
        val knzIntent = Intent(Intent.ACTION_VIEW, Uri.parse("knznav://anchor?node=100")).apply {
            setClass(context, MainActivity::class.java)
        }
        ActivityScenario.launch<MainActivity>(knzIntent).use { scenario ->
            val (vm, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })
            assertNull("knznav:// deep-link launch must have 0 fatal errors", vm.error.value)
            assertFalse("Activity must stay open after knznav:// deep-link", currentActivity(scenario).isFinishing)

            // Resolve a real node/POI from the loaded station through both `knznav://` and `stanavi://`
            // anchor URIs and verify Tier 0 anchor localization (`tier == "anchor"`).
            val targetPoi = controller.state.value.pois.firstOrNull { !it.hidden && it.nodeId != null }
                ?: controller.state.value.pois.first { !it.hidden }
            val queryPart = targetPoi.nodeId?.let { "node=$it" } ?: "poi=${Uri.encode(targetPoi.poiId)}"
            instrumentation.runOnMainSync {
                vm.handleIncomingAnchorUrl("knznav://anchor?$queryPart")
            }
            rule.waitUntil(timeoutMillis = 5_000L) {
                controller.state.value.here?.tier == "anchor"
            }
            assertEquals("anchor", controller.state.value.here?.tier)

            instrumentation.runOnMainSync {
                vm.handleIncomingAnchorUrl("stanavi://anchor?$queryPart")
            }
            rule.waitUntil(timeoutMillis = 5_000L) {
                controller.state.value.here?.tier == "anchor"
            }
            assertNull("stanavi:// deep-link must have 0 fatal errors", vm.error.value)
            assertEquals("anchor", controller.state.value.here?.tier)

            // Exercise ManualPeek floor selection during Active Nav and return to active floor.
            val floors = controller.state.value.station?.floors.orEmpty()
            assertTrue("station must have at least 2 floors to test ManualPeek", floors.size >= 2)
            val dest = HardwareTestSupport.pickMultiFloorDestination(controller)
            instrumentation.runOnMainSync {
                controller.directions(dest)
                controller.startNav()
                // Pause Demo Walk so short routes cannot auto-arrive before verifying ManualPeek.
                controller.setPlaying(false)
            }
            rule.waitUntil(timeoutMillis = 10_000L) {
                controller.state.value.phase is Phase.Navigating
            }
            val activeFloorBefore = vm.mapHost.frames.value?.activeFloor ?: 0
            val peekFloor = floors.indices.first { it != activeFloorBefore }

            instrumentation.runOnMainSync { controller.setFloor(peekFloor) }
            rule.waitUntil(timeoutMillis = 5_000L) {
                val nav = controller.state.value.phase as? Phase.Navigating
                nav != null && nav.manualPeek && !nav.following && vm.mapHost.frames.value?.activeFloor == peekFloor
            }

            // Return to active floor via Recenter button / setFollowing(true).
            if (HardwareTestSupport.hasNode(rule, hasTestTag("map.recenter"))) {
                rule.onNodeWithTag("map.recenter").performClick()
            } else {
                instrumentation.runOnMainSync { controller.setFollowing(true) }
            }
            rule.waitUntil(timeoutMillis = 5_000L) {
                val nav = controller.state.value.phase as? Phase.Navigating
                nav != null && !nav.manualPeek && nav.following
            }

            instrumentation.runOnMainSync { controller.endNav() }
        }
    }

    // ── 6. PR-FT1: Field Trace Recorder End-to-End ──

    @Test
    fun pr_ft1_field_trace_recorder_hud_pill_marks_and_jsonl_integrity() {
        val tracesDir = File(context.cacheDir, FieldTraceRecorder.TRACES_DIR_NAME)
        val existingBefore = tracesDir.listFiles()?.map { it.name }?.toSet().orEmpty()
        var recordedFile: File? = null

        try {
            launchMain().use { scenario ->
                val (_, controller) = HardwareTestSupport.waitForStationReady(rule, { currentActivity(scenario) })

                // Toggle `menu.fieldTrace.toggle` ON in Settings.
                openMenu(controller)
                rule.onNodeWithTag("menu.fieldTrace.toggle").performScrollTo().assertIsDisplayed().performClick()
                closeMenu(controller)

                // Assert HUD pill (`REC MM:SS.t`), `Mark`, and `Stop` buttons appear.
                rule.waitUntil(timeoutMillis = 5_000L) {
                    rule.onAllNodesWithTag("fieldTrace.recPill").fetchSemanticsNodes().isNotEmpty() &&
                        rule.onAllNodesWithTag("fieldTrace.markButton").fetchSemanticsNodes().isNotEmpty()
                }
                rule.onNodeWithTag("fieldTrace.recPill").assertIsDisplayed()
                rule.onNodeWithTag("fieldTrace.markButton").assertIsDisplayed()
                rule.onNodeWithTag("fieldTrace.stopButton").assertIsDisplayed()

                // Tap `Mark` twice with monotonic spacing.
                rule.onNodeWithTag("fieldTrace.markButton").performClick()
                rule.waitUntil(timeoutMillis = 5_000L) { controller.state.value.fieldTraceMarkCount == 1 }
                SystemClock.sleep(120L)
                rule.onNodeWithTag("fieldTrace.markButton").performClick()
                rule.waitUntil(timeoutMillis = 5_000L) { controller.state.value.fieldTraceMarkCount == 2 }

                // Stop cleanly without spawning the OS Share Chooser over the test runner.
                instrumentation.runOnMainSync {
                    recordedFile = controller.setFieldTraceRecording(false, triggerShareOnStop = false)
                }
                rule.waitUntil(timeoutMillis = 5_000L) {
                    !controller.state.value.fieldTraceRecording &&
                        rule.onAllNodesWithTag("fieldTrace.recPill").fetchSemanticsNodes().isEmpty()
                }
            }

            // Verify resulting `.jsonl` file in `cacheDir/traces/`.
            val traceFile = recordedFile ?: tracesDir.listFiles()
                ?.firstOrNull { it.isFile && it.extension == "jsonl" && it.name !in existingBefore }
            assertNotNull("stopped Field Trace must produce a .jsonl file in cacheDir/traces/", traceFile)
            val file = traceFile!!
            assertTrue("trace file must be non-empty", file.length() > 0L)

            val lines = file.readLines(Charsets.UTF_8).filter { it.isNotBlank() }
            assertTrue("trace must contain header + marks + footer (got ${lines.size} lines)", lines.size >= 4)

            val records = lines.map { KnzJson.parseToJsonElement(it).jsonObject }
            val header = records.first()
            assertEquals("header", header["type"]?.jsonPrimitive?.content)
            assertEquals(FieldTraceRecorder.SCHEMA, header["schema"]?.jsonPrimitive?.content)
            assertEquals("android", header["platform"]?.jsonPrimitive?.content)

            val marks = records.filter { it["type"]?.jsonPrimitive?.content == "mark" }
            assertEquals("expected exactly 2 mark records", 2, marks.size)
            val elapsed1 = marks[0]["elapsed_ms"]!!.jsonPrimitive.long
            val elapsed2 = marks[1]["elapsed_ms"]!!.jsonPrimitive.long
            assertTrue("mark elapsed_ms must be non-negative ($elapsed1)", elapsed1 >= 0L)
            assertTrue("mark elapsed_ms must be monotonic ($elapsed1 <= $elapsed2)", elapsed2 >= elapsed1)
            assertEquals(1, marks[0]["seq"]?.jsonPrimitive?.int)
            assertEquals(2, marks[1]["seq"]?.jsonPrimitive?.int)

            val footer = records.last()
            assertEquals("footer", footer["type"]?.jsonPrimitive?.content)
            assertEquals(2, footer["mark_count"]?.jsonPrimitive?.int)
        } finally {
            recordedFile?.delete()
            tracesDir.listFiles()
                ?.filter { it.isFile && it.extension == "jsonl" && it.name !in existingBefore }
                ?.forEach { it.delete() }
        }
    }
}
