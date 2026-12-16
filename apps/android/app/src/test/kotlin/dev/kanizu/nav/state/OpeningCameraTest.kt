package dev.kanizu.nav.state

import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.map.showOpeningView
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * The map's camera through the host's attach sequence and the sheet's layout. [CameraMap] keeps the camera the way
 * `knz-ffi`'s map does:
 * - The first sized viewport (the surface's first attach) frames the whole station whatever was asked before, and a
 *   later viewport frames again only a view that is still the station's, and not into a sliver of free area.
 * - A framing shows its focus at the centre of the free area the padding leaves, and keeps it there across padding
 *   changes until a jump (`map.fly_to`) or a gesture. A jump keeps the place on screen where the last framing put it.
 */
class OpeningCameraTest {
    private class CameraMap(private val station: Goal, val view: View) : JsonCaller {
        private val recorder = FakeMap()
        var goal = Goal(0.0, 0.0, 0.0)
        /** Where the focus shows below the view's centre, in dp (`Rig::shift_y`). */
        private var shift = 0.0
        private var centred = false
        private var framesStation = false
        private var framed = false
        private var top = view.top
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
                "map.frame_station" -> frameStation()
                "map.frame_route", "map.show_route_floor" -> frame(ROUTE)
                "map.focus_poi" -> frame(POI)
            }
            return recorder.call(method, payload)
        }

        private fun frame(to: Goal) {
            framesStation = false
            centre()
            goal = to
        }

        private fun frameStation() {
            frame(station)
            framesStation = true
        }

        private fun centre() {
            centred = true
            shift = (top + view.height - bottom) / 2 - view.height / 2
        }

        /** `Map::adopt_viewport`: the surface's attach, or a new padding with the sheet [bottom] dp tall. */
        fun viewport(bottom: Double) {
            val changed = framed && bottom != this.bottom
            val sliver = framesStation && view.height - bottom - top < view.height * MIN_REFRAME_HEIGHT
            if (sliver) centred = false
            this.bottom = bottom
            if (centred) centre()
            if (!framed) frameStation() else if (changed && framesStation && !sliver) frameStation()
            framed = true
        }

        /** A pan or pinch: the traveller's own view, where it shows now. */
        fun pan() {
            framesStation = false
            centred = false
            goal = Goal(goal.east + 25.0, goal.north, goal.span * 2)
        }

        /** Where the focus shows, in dp from the top of the view. */
        val focusY get() = view.height / 2 + shift

        /** The centre of what the chrome and the sheet leave free. */
        val freeCentre get() = (top + view.height - bottom) / 2

        val sheetTop get() = view.height - bottom

        fun count(method: String) = recorder.count(method)
    }

    data class Goal(val east: Double, val north: Double, val span: Double)

    /** A window [height] dp tall whose chrome ends [top] dp down. */
    data class View(val height: Double, val top: Double)

    private val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
    private val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)

    private fun open(map: CameraMap, session: JsonCaller = FakeSession(), live: Boolean = false) =
        StationController(session, prefs = object : GuidancePrefsStore {
            override fun getLiveSensorsEnabled() = live
        }).also {
            it.map = map
            it.load(info, pois, Lang.Ja)
        }

    /** MapHost on a map's first attach, with the padding it has: the map frames the station, then the controller. */
    private fun firstAttach(map: CameraMap, controller: StationController, bottom: Double = BROWSE) {
        map.viewport(bottom)
        showOpeningView(map) { controller.onMapAttached() }
    }

    /**
     * The sheet rests at [bottom] dp for the controller's phase: MapHost adopts a new padding (the map frames again
     * what is still the station, then the controller), then StaNaviApp tells the controller.
     */
    private fun settle(map: CameraMap, controller: StationController, bottom: Double = BROWSE) {
        map.viewport(bottom)
        controller.onViewportChanged()
        controller.onLayoutSettled()
    }

    /** The cold start: the padding first, which attaches the surface, then the layout signal for it. */
    private fun coldOpen(map: CameraMap, controller: StationController) {
        firstAttach(map, controller)
        controller.onLayoutSettled()
    }

    private fun locateGoal(map: CameraMap, controller: StationController): Goal {
        controller.locate()
        return map.goal
    }

    private fun assertDotInFreeArea(map: CameraMap) {
        assertEquals(PIN, map.goal)
        assertTrue("the blue dot (${map.focusY} dp) above the sheet (${map.sheetTop} dp)", map.focusY + DOT_RING < map.sheetTop)
        assertEquals("the blue dot at the centre of the room the sheet leaves", map.freeCentre, map.focusY, 0.01)
    }

    @Test
    fun the_demo_blue_dot_survives_the_first_attach_and_later_padding() {
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map)
        coldOpen(map, controller)
        assertEquals(134.0, map.focusY, 0.01)
        settle(map, controller, PEEK)
        settle(map, controller)
        assertEquals(PIN, map.goal)
        assertEquals("the same view as Locate", locateGoal(map, controller), map.goal)
        assertEquals(134.0, map.focusY, 0.01)
    }

    @Test
    fun a_delayed_attach_still_opens_on_the_blue_dot() {
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map)
        // The surface comes late: the sheet has settled and the controller works on meanwhile without moving the camera.
        controller.setLang(Lang.En)
        controller.onViewportChanged()
        controller.onLayoutSettled()
        firstAttach(map, controller)
        assertDotInFreeArea(map)
    }

    @Test
    fun a_package_opened_over_a_lowered_sheet_shows_its_dot_once_the_sheet_settles() {
        for (view in listOf(LANDSCAPE, PORTRAIT)) {
            val first = CameraMap(STATION, view)
            val firstController = open(first)
            coldOpen(first, firstController)
            settle(first, firstController, PEEK)
            // The new map attaches at once, in the room the old Results sheet left on its peek.
            val map = CameraMap(Goal(80.0, -40.0, 500.0), view)
            val controller = open(map)
            firstAttach(map, controller, PEEK)
            settle(map, controller)
            assertDotInFreeArea(map)
            locateGoal(map, controller)
            assertDotInFreeArea(map)
            assertFalse(firstController.onMapAttached())
        }
    }

    @Test
    fun a_package_opened_over_the_same_sheet_shows_its_dot_without_a_padding_change() {
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map)
        firstAttach(map, controller)
        // The old Browse sheet rested where the new one does: no new padding, only the layout signal.
        controller.onLayoutSettled()
        assertDotInFreeArea(map)
    }

    @Test
    fun the_layout_signal_alone_moves_nothing_before_the_first_attach_and_the_opening_shows_once() {
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map)
        val loaded = map.count("map.fly_to")
        controller.onLayoutSettled()
        assertEquals(loaded, map.count("map.fly_to"))
        coldOpen(map, controller)
        val flights = map.count("map.fly_to")
        settle(map, controller, PEEK)
        controller.onLayoutSettled()
        assertEquals("no second opening when the sheet moves", flights, map.count("map.fly_to"))
    }

    @Test
    fun a_reattach_keeps_the_view_the_traveller_chose() {
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map)
        coldOpen(map, controller)
        map.pan()
        val panned = map.goal
        val shown = map.focusY
        // Surface recreated, app resumed, Compose recomposed: the host does not call it again, and it would refuse.
        map.viewport(BROWSE)
        assertFalse(controller.onMapAttached())
        settle(map, controller, PEEK)
        settle(map, controller)
        assertEquals(panned, map.goal)
        assertEquals("no jump when the sheet or the window changes", shown, map.focusY, 0.0)
    }

    @Test
    fun a_gesture_or_camera_move_before_the_layout_settles_drops_the_opening_view() {
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map)
        firstAttach(map, controller, PEEK)
        controller.onUserGesture()
        settle(map, controller)
        assertEquals(STATION, map.goal)

        val routed = CameraMap(STATION, LANDSCAPE)
        val router = open(routed)
        firstAttach(routed, router, PEEK)
        router.directions(router.state.value.pois.first { it.poiId == "poi-cafe" })
        // The previewed route is framed again for the room the viewport leaves, not the blue dot.
        settle(routed, router)
        assertEquals(ROUTE, routed.goal)
    }

    @Test
    fun without_a_fix_the_map_opens_on_the_whole_station() {
        val failing = FakeSession()
        val noPin = JsonCaller { method, payload -> if (method == "position.pin") error("no fix") else failing.call(method, payload) }
        val map = CameraMap(STATION, LANDSCAPE)
        val controller = open(map, session = noPin)
        coldOpen(map, controller)
        assertEquals(STATION, map.goal)
        assertEquals(null, controller.state.value.here)

        val live = CameraMap(STATION, LANDSCAPE)
        val liveController = open(live, live = true)
        coldOpen(live, liveController)
        assertEquals("live mode makes up no position to open on", STATION, live.goal)
        assertEquals(null, liveController.state.value.here)
    }

    private companion object {
        /** As the native probe measured: the station's centre, 331 m across. */
        val STATION = Goal(0.0, 0.0005264282, 331.31534)
        /** The demo pin at the exit (FakeSession's estimate), at Locate's 60 m. */
        val PIN = Goal(0.0, 0.0, 60.0)
        val ROUTE = Goal(20.0, 15.0, 90.0)
        val POI = Goal(40.0, 30.0, 60.0)
        /** 800 × 360 dp with the search field ending 88 dp down, and 400 × 800 dp under a 64 dp one. */
        val LANDSCAPE = View(360.0, 88.0)
        val PORTRAIT = View(800.0, 64.0)
        /** The Browse sheet's height, and a sheet on its peek with the navigation bar, in dp. */
        const val BROWSE = 180.0
        const val PEEK = 60.0
        /** The blue dot's ring, in dp. */
        const val DOT_RING = 10.0
        /** `knz-ffi`'s `MIN_REFRAME_HEIGHT`: a station framing is not slid into less of the view than this. */
        const val MIN_REFRAME_HEIGHT = 0.3
    }
}
