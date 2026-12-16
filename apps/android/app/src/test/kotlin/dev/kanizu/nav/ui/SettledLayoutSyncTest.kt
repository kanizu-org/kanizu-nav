package dev.kanizu.nav.ui

import androidx.compose.runtime.MonotonicFrameClock
import androidx.compose.runtime.saveable.SaverScope
import androidx.compose.ui.unit.Density
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.map.showOpeningView
import dev.kanizu.nav.state.DemoWalk
import dev.kanizu.nav.state.FakeMap
import dev.kanizu.nav.state.FakeSession
import dev.kanizu.nav.state.GuidancePrefsStore
import dev.kanizu.nav.state.PACKAGE_INFO_JSON
import dev.kanizu.nav.state.POIS_JSON
import dev.kanizu.nav.state.Phase
import dev.kanizu.nav.state.RouteEndpoint
import dev.kanizu.nav.state.RouteEndpointSlot
import dev.kanizu.nav.state.RouteProfile
import dev.kanizu.nav.state.StationController
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * Targeted regression tests for Compose sheet/owner/padding synchronization across package
 * switches, transient frames, late surface attach, equal-padding switches, gestures, routes,
 * user-chosen floors, live/no-fix fallbacks, and restored sheets.
 */
class SettledLayoutSyncTest {
    /** Stepped frame clock so springs remain in-flight until frames are explicitly advanced. */
    private class ManualFrameClock : MonotonicFrameClock {
        private var nanos = 0L
        private val waiters = ArrayDeque<CompletableDeferred<Long>>()

        override suspend fun <R> withFrameNanos(onFrame: (Long) -> R): R {
            val d = CompletableDeferred<Long>()
            waiters.addLast(d)
            return onFrame(d.await())
        }

        fun step(frames: Int = 1, frameNanos: Long = 16_000_000L) {
            repeat(frames) {
                nanos += frameNanos
                val batch = ArrayList<CompletableDeferred<Long>>(waiters.size)
                while (waiters.isNotEmpty()) batch.add(waiters.removeFirst())
                for (w in batch) w.complete(nanos)
            }
        }
    }

    /** Camera model matching `knz-ffi` projection rules (same rules as `OpeningCameraTest`). */
    private class CameraMap(private val station: Goal, val view: View) : JsonCaller {
        private val recorder = FakeMap()
        var goal = Goal(0.0, 0.0, 0.0)
        var activeFloorLevelId: String? = null
        private var shift = 0.0
        private var centred = false
        private var framesStation = false
        private var framed = false
        private var top = view.topDp
        private var bottom = 0.0

        override fun call(method: String, payload: String): String {
            val body = payload.takeIf { it.isNotBlank() }?.let { KnzJson.parseToJsonElement(it).jsonObject }
            when (method) {
                "map.fly_to" -> {
                    framesStation = false
                    centred = false
                    goal = Goal(
                        body?.get("east")?.jsonPrimitive?.double ?: goal.east,
                        body?.get("north")?.jsonPrimitive?.double ?: goal.north,
                        body?.get("span_m")?.jsonPrimitive?.double ?: goal.span,
                    )
                }
                "map.set_floor" -> {
                    activeFloorLevelId = body?.get("level_id")?.jsonPrimitive?.content ?: activeFloorLevelId
                }
                "map.frame_station" -> {
                    framesStation = true
                    centre()
                    goal = station
                }
                "map.frame_route", "map.show_route_floor" -> {
                    framesStation = false
                    centre()
                    goal = ROUTE
                }
                "map.focus_poi" -> {
                    framesStation = false
                    centre()
                    goal = POI
                }
            }
            return recorder.call(method, payload)
        }

        private fun centre() {
            centred = true
            shift = (top + view.heightDp - bottom) / 2.0 - view.heightDp / 2.0
        }

        fun viewport(topDp: Double, bottomDp: Double) {
            val changed = framed && (bottomDp != bottom || topDp != top)
            val sliver = framesStation && view.heightDp - bottomDp - topDp < view.heightDp * MIN_REFRAME_HEIGHT
            if (sliver) centred = false
            this.top = topDp
            this.bottom = bottomDp
            if (centred) centre()
            if (!framed) {
                framesStation = true
                centre()
                goal = station
            } else if (changed && framesStation && !sliver) {
                framesStation = true
                centre()
                goal = station
            }
            framed = true
        }

        fun pan() {
            framesStation = false
            centred = false
            goal = Goal(goal.east + 25.0, goal.north, goal.span * 2.0)
        }

        val focusYDp get() = view.heightDp / 2.0 + shift
        val focusYPx get() = focusYDp * view.density
        val freeCentreDp get() = (top + view.heightDp - bottom) / 2.0
        val freeCentrePx get() = freeCentreDp * view.density
        fun count(method: String) = recorder.count(method)
    }

    private data class Goal(val east: Double, val north: Double, val span: Double)

    private data class View(
        val name: String,
        val widthPx: Int,
        val heightPx: Int,
        val density: Float,
        val chromeBottomPx: Float,
        val statusBarPx: Float,
        val gestureBarPx: Float,
    ) {
        val heightDp: Double get() = heightPx / density.toDouble()
        val topDp: Double get() = chromeBottomPx / density.toDouble()
        val composeDensity: Density get() = Density(density = density, fontScale = 1f)

        fun paddingFor(d: Float, sheetHeightPx: Float): List<Float> {
            val h = heightPx.toFloat()
            val bottom = min(max(0f, sheetHeightPx), h * 0.7f).roundToInt()
            val top = max(0f, minOf(chromeBottomPx, h / 2f, h * 0.75f - bottom)).roundToInt()
            return listOf(top / d, 0f, bottom / d, 0f)
        }
    }

    private val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
    private val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)

    private fun openController(map: CameraMap, session: JsonCaller = FakeSession(), live: Boolean = false) =
        StationController(
            session,
            prefs = object : GuidancePrefsStore {
                override fun getLiveSensorsEnabled() = live
            },
        ).also {
            it.map = map
            it.load(info, pois, Lang.En)
        }

    private fun applyLayout(
        layout: SettledMapLayout?,
        map: CameraMap,
        installed: StationController,
        lastPadding: Array<List<Float>?>,
    ) {
        if (layout == null) return
        if (lastPadding[0] != layout.padding) {
            lastPadding[0] = layout.padding
            map.viewport(layout.padding[0].toDouble(), layout.padding[2].toDouble())
            installed.onViewportChanged()
        }
        if (layout.owner === installed) {
            installed.onLayoutSettled()
        }
    }

    /**
     * Reproduces the exact live-device bug observed on Kanizu_API_36 (2400x1080 landscape and
     * 1080x2400 portrait, both directions): after switching from Results peek on station A to
     * station B (Browse), a transient frame hands the new controller the previous controller's
     * composed phase (`Phase.Results`), so `sheet.kind == SheetKind.of(composedPhase)` and
     * `sheet.settled == true` while `sheet.height` is still the old peek height.
     */
    @Test
    fun package_switch_from_results_peek_ignores_transient_stale_phase_frame_and_recenters_locate() {
        for (view in listOf(KANIZU_LANDSCAPE, KANIZU_PORTRAIT)) {
            val clock = ManualFrameClock()
            val sheet = SheetState(CoroutineScope(Dispatchers.Unconfined + clock))
            val resultsDetents = detentsFor(SheetKind.Results, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
            val browseDetents = detentsFor(SheetKind.Browse, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
            val browseHeight = browseDetents.heights[browseDetents.open]

            // Station A in Results lowered to peek.
            sheet.setDetents(resultsDetents)
            sheet.collapse()
            clock.step(120)
            assertTrue(sheet.settled)
            assertTrue(sheet.peeked)
            val peekHeight = sheet.height
            assertTrue(peekHeight < browseHeight - 50f)

            val lastPadding = arrayOf<List<Float>?>(view.paddingFor(view.density, peekHeight))

            // Switch A -> B: map B attaches with A's peek padding.
            val mapB = CameraMap(STATION_B, view)
            val ctrlB = openController(mapB)
            mapB.viewport(lastPadding[0]!![0].toDouble(), lastPadding[0]!![2].toDouble())
            showOpeningView(mapB) { ctrlB.onMapAttached() }

            // Transient frame 1: controller is already ctrlB (live phase = Browse), but unkeyed
            // collectAsState still supplies ctrlA's stale Phase.Results while sheet is still at peek.
            val staleResultsPhase = Phase.Results(title = L10n(en = "Restrooms", ja = "トイレ"), categoryId = "restroom", results = pois)
            val frame1 = resolveSettledMapLayout(
                controller = ctrlB,
                composedPhase = staleResultsPhase,
                sheetKind = sheet.kind,
                sheetHeight = sheet.height,
                sheetSettled = sheet.settled,
                sheetTargetHeight = sheet.targetHeight,
                density = view.density,
                paddingFor = view::paddingFor,
                obstacles = { "[]" },
            )
            assertNull("${view.name}: stale composedPhase frame must not settle ctrlB on old peek height", frame1)
            applyLayout(frame1, mapB, ctrlB, lastPadding)

            // StationSheet switches detents to Browse and begins spring animation.
            sheet.setDetents(browseDetents)
            assertFalse("${view.name}: sheet must not report settled before spring finishes", sheet.settled)
            clock.step(5) // mid-flight
            val midFlight = resolveSettledMapLayout(
                controller = ctrlB,
                composedPhase = ctrlB.state.value.phase,
                sheetKind = sheet.kind,
                sheetHeight = sheet.height,
                sheetSettled = sheet.settled,
                sheetTargetHeight = sheet.targetHeight,
                density = view.density,
                paddingFor = view::paddingFor,
                obstacles = { "[]" },
            )
            assertNull("${view.name}: mid-flight spring must not emit settled layout", midFlight)

            // Spring finishes at Browse detent.
            clock.step(120)
            assertTrue(sheet.settled)
            assertEquals(browseHeight, sheet.height, 0.5f)
            val settled = resolveSettledMapLayout(
                controller = ctrlB,
                composedPhase = ctrlB.state.value.phase,
                sheetKind = sheet.kind,
                sheetHeight = sheet.height,
                sheetSettled = sheet.settled,
                sheetTargetHeight = sheet.targetHeight,
                density = view.density,
                paddingFor = view::paddingFor,
                obstacles = { "[]" },
            )
            assertNotNull("${view.name}: settled Browse layout must emit", settled)
            applyLayout(settled, mapB, ctrlB, lastPadding)

            assertEquals("${view.name}: dot goal must be demo pin", PIN, mapB.goal)
            assertEquals("${view.name}: dot must sit at Browse free-area center", mapB.freeCentrePx, mapB.focusYPx, 1.0)
            // Verify Locate keeps exact Browse free-area center.
            ctrlB.locate()
            assertEquals("${view.name}: Locate must keep Browse free-area center", mapB.freeCentrePx, mapB.focusYPx, 1.0)
        }
    }

    /**
     * Explicitly models a transient frame where `sheet.kind` already matches the new owner's
     * `SheetKind.Browse` and `sheet.settled` is still `true`, even though `sheet.height` is
     * still the old `Results` peek height (mismatching `sheet.targetHeight`).
     */
    @Test
    fun transient_frame_with_matching_kind_and_settled_true_but_old_height_does_not_frame_early() {
        for (view in listOf(KANIZU_LANDSCAPE, KANIZU_PORTRAIT)) {
            val resultsDetents = detentsFor(SheetKind.Results, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
            val browseDetents = detentsFor(SheetKind.Browse, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
            val peekHeight = resultsDetents.heights.first()
            val browseHeight = browseDetents.heights[browseDetents.open]
            val lastPadding = arrayOf<List<Float>?>(view.paddingFor(view.density, peekHeight))

            val map = CameraMap(STATION_B, view)
            val ctrl = openController(map)
            map.viewport(lastPadding[0]!![0].toDouble(), lastPadding[0]!![2].toDouble())
            showOpeningView(map) { ctrl.onMapAttached() }
            val flightsBefore = map.count("map.fly_to")

            // Transient frame: kind == Browse, settled == true, but height is still old peekHeight != browseHeight.
            val staleHeightFrame = resolveSettledMapLayout(
                controller = ctrl,
                composedPhase = Phase.Browse,
                sheetKind = SheetKind.Browse,
                sheetHeight = peekHeight,
                sheetSettled = true,
                sheetTargetHeight = browseHeight,
                density = view.density,
                paddingFor = view::paddingFor,
                obstacles = { "[]" },
            )
            assertNull("${view.name}: kind=Browse + settled=true with stale peek height must be rejected", staleHeightFrame)
            applyLayout(staleHeightFrame, map, ctrl, lastPadding)
            assertEquals("${view.name}: opening fly_to must not fire on stale height", flightsBefore, map.count("map.fly_to"))

            // Truly settled Browse frame: height == browseHeight.
            val settledFrame = resolveSettledMapLayout(
                controller = ctrl,
                composedPhase = Phase.Browse,
                sheetKind = SheetKind.Browse,
                sheetHeight = browseHeight,
                sheetSettled = true,
                sheetTargetHeight = browseHeight,
                density = view.density,
                paddingFor = view::paddingFor,
                obstacles = { "[]" },
            )
            assertNotNull(settledFrame)
            applyLayout(settledFrame, map, ctrl, lastPadding)
            assertEquals(flightsBefore + 1, map.count("map.fly_to"))
            assertEquals(PIN, map.goal)
            assertEquals(map.freeCentrePx, map.focusYPx, 1.0)
            ctrl.locate()
            assertEquals(map.freeCentrePx, map.focusYPx, 1.0)
        }
    }

    @Test
    fun unmeasured_sheet_before_first_setDetents_does_not_emit_zero_padding() {
        val view = KANIZU_LANDSCAPE
        val sheet = SheetState(CoroutineScope(Dispatchers.Unconfined + ManualFrameClock()))
        // Before StationSheet calls setDetents, height=0, settled=true, kind=null, targetHeight=null.
        val beforeMeasure = resolveSettledMapLayout(
            controller = null,
            composedPhase = Phase.Browse,
            sheetKind = sheet.kind,
            sheetHeight = sheet.height,
            sheetSettled = sheet.settled,
            sheetTargetHeight = sheet.targetHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        assertNull("unmeasured sheet must not emit bogus 0 px bottom padding", beforeMeasure)
    }

    @Test
    fun equal_padding_switch_late_surface_and_pick_on_map_keep_working() {
        val view = KANIZU_LANDSCAPE
        val browseDetents = detentsFor(SheetKind.Browse, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
        val browseHeight = browseDetents.heights[browseDetents.open]
        val browsePadding = view.paddingFor(view.density, browseHeight)

        // 1. Equal-padding switch (Browse -> Browse): padding unchanged, owner still receives onLayoutSettled once.
        val mapB = CameraMap(STATION_B, view)
        val ctrlB = openController(mapB)
        mapB.viewport(browsePadding[0].toDouble(), browsePadding[2].toDouble())
        showOpeningView(mapB) { ctrlB.onMapAttached() }
        val lastPadding = arrayOf<List<Float>?>(browsePadding)
        val equalFrame = resolveSettledMapLayout(
            controller = ctrlB,
            composedPhase = Phase.Browse,
            sheetKind = SheetKind.Browse,
            sheetHeight = browseHeight,
            sheetSettled = true,
            sheetTargetHeight = browseHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        assertNotNull(equalFrame)
        applyLayout(equalFrame, mapB, ctrlB, lastPadding)
        assertEquals(PIN, mapB.goal)
        assertEquals(mapB.freeCentrePx, mapB.focusYPx, 1.0)
        val flightsAfterFirst = mapB.count("map.fly_to")
        // Repeated settled emission must not re-run opening view.
        applyLayout(equalFrame, mapB, ctrlB, lastPadding)
        assertEquals(flightsAfterFirst, mapB.count("map.fly_to"))

        // 2. Late surface attach (layout settled before map attaches).
        val mapLate = CameraMap(STATION_B, view)
        val ctrlLate = openController(mapLate)
        val lateFrame = resolveSettledMapLayout(
            controller = ctrlLate,
            composedPhase = Phase.Browse,
            sheetKind = SheetKind.Browse,
            sheetHeight = browseHeight,
            sheetSettled = true,
            sheetTargetHeight = browseHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        assertNotNull(lateFrame)
        ctrlLate.onLayoutSettled()
        mapLate.viewport(browsePadding[0].toDouble(), browsePadding[2].toDouble())
        showOpeningView(mapLate) { ctrlLate.onMapAttached() }
        assertEquals(PIN, mapLate.goal)
        assertEquals(mapLate.freeCentrePx, mapLate.focusYPx, 1.0)

        // 3. PickOnMap has no sheet and emits 0 bottom padding even if sheet state is unmeasured/other kind.
        val pickMap = CameraMap(STATION_B, view)
        val pickCtrl = openController(pickMap)
        pickCtrl.directions(pickCtrl.state.value.pois.first { it.poiId == "poi-cafe" })
        pickCtrl.editEndpoint(RouteEndpointSlot.Origin)
        pickCtrl.beginMapPick()
        assertTrue(pickCtrl.state.value.phase is Phase.PickOnMap)
        val pickFrame = resolveSettledMapLayout(
            controller = pickCtrl,
            composedPhase = pickCtrl.state.value.phase,
            sheetKind = SheetKind.Preview,
            sheetHeight = 500f,
            sheetSettled = false,
            sheetTargetHeight = 500f,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        assertNotNull(pickFrame)
        assertEquals(0f, pickFrame!!.padding[2], 0.01f)
        assertEquals(pickCtrl, pickFrame.owner)
    }

    @Test
    fun gestures_routes_user_floor_and_no_fix_or_live_fallbacks_are_preserved() {
        val view = KANIZU_LANDSCAPE
        val resultsDetents = detentsFor(SheetKind.Results, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
        val browseDetents = detentsFor(SheetKind.Browse, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
        val peekHeight = resultsDetents.heights.first()
        val browseHeight = browseDetents.heights[browseDetents.open]
        val peekPadding = view.paddingFor(view.density, peekHeight)

        // Explicit user gesture before Browse settles drops opening view.
        val gestMap = CameraMap(STATION_B, view)
        val gestCtrl = openController(gestMap)
        gestMap.viewport(peekPadding[0].toDouble(), peekPadding[2].toDouble())
        showOpeningView(gestMap) { gestCtrl.onMapAttached() }
        gestCtrl.onUserGesture()
        gestMap.pan()
        val pannedGoal = gestMap.goal
        val settled = resolveSettledMapLayout(
            controller = gestCtrl,
            composedPhase = Phase.Browse,
            sheetKind = SheetKind.Browse,
            sheetHeight = browseHeight,
            sheetSettled = true,
            sheetTargetHeight = browseHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        applyLayout(settled, gestMap, gestCtrl, arrayOf(peekPadding))
        assertEquals("user pan must not be overwritten by opening view", pannedGoal, gestMap.goal)

        // User-chosen floor before Browse settles is preserved.
        val floorMap = CameraMap(STATION_B, view)
        val floorCtrl = openController(floorMap)
        floorMap.viewport(peekPadding[0].toDouble(), peekPadding[2].toDouble())
        showOpeningView(floorMap) { floorCtrl.onMapAttached() }
        val otherFloorIdx = info.floors.indices.first { info.floors[it].canonicalLevelId != floorCtrl.state.value.here?.levelId }
        floorCtrl.setFloor(otherFloorIdx)
        val chosenLevelId = floorMap.activeFloorLevelId
        val settledFloor = resolveSettledMapLayout(
            controller = floorCtrl,
            composedPhase = Phase.Browse,
            sheetKind = SheetKind.Browse,
            sheetHeight = browseHeight,
            sheetSettled = true,
            sheetTargetHeight = browseHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        applyLayout(settledFloor, floorMap, floorCtrl, arrayOf(peekPadding))
        assertEquals("user-chosen floor must not snap back", chosenLevelId, floorMap.activeFloorLevelId)

        // Live mode & no-fix fallback stay on station view.
        val liveMap = CameraMap(STATION_B, view)
        val liveCtrl = openController(liveMap, live = true)
        liveMap.viewport(peekPadding[0].toDouble(), peekPadding[2].toDouble())
        showOpeningView(liveMap) { liveCtrl.onMapAttached() }
        val settledLive = resolveSettledMapLayout(
            controller = liveCtrl,
            composedPhase = Phase.Browse,
            sheetKind = SheetKind.Browse,
            sheetHeight = browseHeight,
            sheetSettled = true,
            sheetTargetHeight = browseHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        applyLayout(settledLive, liveMap, liveCtrl, arrayOf(peekPadding))
        assertEquals(STATION_B, liveMap.goal)
        assertNull(liveCtrl.state.value.here)

        // Route preview opened before Browse settles keeps route framing.
        val routeMap = CameraMap(STATION_B, view)
        val routeCtrl = openController(routeMap)
        routeMap.viewport(peekPadding[0].toDouble(), peekPadding[2].toDouble())
        showOpeningView(routeMap) { routeCtrl.onMapAttached() }
        routeCtrl.directions(routeCtrl.state.value.pois.first { it.poiId == "poi-cafe" })
        val previewDetents = detentsFor(SheetKind.Preview, view.heightPx.toFloat(), view.statusBarPx, view.gestureBarPx, view.composeDensity)
        val settledPreview = resolveSettledMapLayout(
            controller = routeCtrl,
            composedPhase = routeCtrl.state.value.phase,
            sheetKind = SheetKind.Preview,
            sheetHeight = previewDetents.medium,
            sheetSettled = true,
            sheetTargetHeight = previewDetents.medium,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        assertNotNull(settledPreview)
        applyLayout(settledPreview, routeMap, routeCtrl, arrayOf(peekPadding))
        assertEquals("previewed route must stay framed instead of opening dot", ROUTE, routeMap.goal)

        // No-fix fallback stays on station view.
        val baseSession = FakeSession()
        val noFixSession = JsonCaller { m, p -> if (m == "position.pin") error("no fix") else baseSession.call(m, p) }
        val noFixMap = CameraMap(STATION_B, view)
        val noFixCtrl = openController(noFixMap, session = noFixSession)
        noFixMap.viewport(peekPadding[0].toDouble(), peekPadding[2].toDouble())
        showOpeningView(noFixMap) { noFixCtrl.onMapAttached() }
        val settledNoFix = resolveSettledMapLayout(
            controller = noFixCtrl,
            composedPhase = Phase.Browse,
            sheetKind = SheetKind.Browse,
            sheetHeight = browseHeight,
            sheetSettled = true,
            sheetTargetHeight = browseHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        applyLayout(settledNoFix, noFixMap, noFixCtrl, arrayOf(peekPadding))
        assertEquals(STATION_B, noFixMap.goal)
        assertNull(noFixCtrl.state.value.here)

        // Restored sheet state after recreation settles cleanly at its restored detent.
        val clock = ManualFrameClock()
        val scope = CoroutineScope(Dispatchers.Unconfined + clock)
        val saver = SheetState.saver(scope)
        val original = SheetState(scope).apply { setDetents(browseDetents) }
        val saved = with(saver) { SaverScope { true }.save(original) }!!
        val restored = saver.restore(saved)!!.apply { setDetents(browseDetents) }
        val restoredLayout = resolveSettledMapLayout(
            controller = gestCtrl,
            composedPhase = Phase.Browse,
            sheetKind = restored.kind,
            sheetHeight = restored.height,
            sheetSettled = restored.settled,
            sheetTargetHeight = restored.targetHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )
        assertNotNull("restored sheet must resolve settled layout immediately", restoredLayout)
    }

    @Test
    fun warning_remeasurement_during_drag_gates_settled_layout_until_release_and_publishes_current_padding() {
        val view = View(
            name = "portrait 800dp @ 2x",
            widthPx = 800,
            heightPx = 1600,
            density = 2f,
            chromeBottomPx = 200f,
            statusBarPx = 48f,
            gestureBarPx = 48f,
        )
        val clock = ManualFrameClock()
        val sheet = SheetState(CoroutineScope(Dispatchers.Unconfined + clock))
        val navPhase = Phase.Navigating(
            destination = RouteEndpoint.CurrentLocation,
            profile = RouteProfile.Fastest,
            plan = RoutePlan(outcome = "route"),
            walk = DemoWalk(totalM = 100.0),
        )
        fun detents(minDp: Float) = detentsFor(
            SheetKind.Navigating,
            view.heightPx.toFloat(),
            view.statusBarPx,
            view.gestureBarPx,
            view.composeDensity,
            minOpenHeightPx = minDp * view.density,
        )
        fun layout() = resolveSettledMapLayout(
            controller = null,
            composedPhase = navPhase,
            sheetKind = sheet.kind,
            sheetHeight = sheet.height,
            sheetSettled = sheet.settled,
            sheetTargetHeight = sheet.targetHeight,
            density = view.density,
            paddingFor = view::paddingFor,
            obstacles = { "[]" },
        )

        sheet.setDetents(detents(132f)) // [312, 848]
        assertEquals(156f, layout()!!.padding[2], 0.01f)

        // Drag up 400 px -> 712 px (356 dp); warning 132 -> 164 dp must NOT emit settled layout.
        sheet.dragBy(-400f)
        assertNull("dragging sheet must gate settled layout", layout())
        sheet.setDetents(detents(164f)) // [376, 848]
        assertEquals(712f, sheet.height, 0.1f)
        assertNull("warning remeasurement during drag must not emit settled layout", layout())

        // Release at zero velocity -> springs to 848 px (424 dp), gated while mid-spring.
        sheet.settle(0f)
        clock.step(3)
        assertNull("post-release spring must gate settled layout until finished", layout())
        clock.step(120)
        val settledExpanded = layout()
        assertNotNull("settled expanded layout must emit after spring finishes", settledExpanded)
        assertEquals(424f, settledExpanded!!.padding[2], 0.01f)

        // Downward fling after remeasurement emits updated 188 dp padding (no stale 156 dp padding).
        sheet.dragBy(120f)
        assertNull(layout())
        sheet.settle(detents(164f).flingPx * 2f)
        clock.step(120)
        val settledWarn = layout()
        assertNotNull(settledWarn)
        assertEquals(188f, settledWarn!!.padding[2], 0.01f)

        // Clearing warning while settled immediately publishes updated 156 dp padding.
        sheet.setDetents(detents(132f))
        val settledClear = layout()
        assertNotNull(settledClear)
        assertEquals(156f, settledClear!!.padding[2], 0.01f)
    }

    private companion object {
        val STATION_B = Goal(80.0, -40.0, 500.0)
        val PIN = Goal(0.0, 0.0, 60.0)
        val ROUTE = Goal(20.0, 15.0, 90.0)
        val POI = Goal(40.0, 30.0, 60.0)
        const val MIN_REFRAME_HEIGHT = 0.3

        // Exact Kanizu_API_36 dimensions measured in nav-device/REPORT.md (density = 2.625).
        val KANIZU_LANDSCAPE = View(
            name = "Kanizu_API_36 landscape 2400x1080",
            widthPx = 2400,
            heightPx = 1080,
            density = 2.625f,
            chromeBottomPx = 240f,
            statusBarPx = 63f,
            gestureBarPx = 0f,
        )
        val KANIZU_PORTRAIT = View(
            name = "Kanizu_API_36 portrait 1080x2400",
            widthPx = 1080,
            heightPx = 2400,
            density = 2.625f,
            chromeBottomPx = 318f,
            statusBarPx = 126f,
            gestureBarPx = 145f,
        )
    }
}
