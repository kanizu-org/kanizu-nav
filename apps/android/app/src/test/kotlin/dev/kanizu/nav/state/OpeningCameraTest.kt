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
import org.junit.Test

/**
 * The map's camera through the host's attach sequence. [CameraMap] keeps the camera goal the way `knz-ffi`'s map
 * does: the first sized viewport (the surface's first attach) frames the whole station whatever was asked before,
 * and a later viewport frames again only a view that is still the station's.
 */
class OpeningCameraTest {
    private class CameraMap(private val station: Goal) : JsonCaller {
        private val recorder = FakeMap()
        var goal = Goal(0.0, 0.0, 0.0)
        private var framesStation = false
        private var framed = false

        override fun call(method: String, payload: String): String {
            val body = payload.takeIf { it.isNotBlank() }?.let { KnzJson.parseToJsonElement(it).jsonObject }
            when (method) {
                "map.fly_to" -> {
                    framesStation = false
                    goal = Goal(
                        body?.get("east")?.jsonPrimitive?.double ?: goal.east,
                        body?.get("north")?.jsonPrimitive?.double ?: goal.north,
                        body?.get("span_m")?.jsonPrimitive?.double ?: goal.span,
                    )
                }
                "map.frame_station" -> frameStation()
                "map.frame_route", "map.show_route_floor" -> {
                    framesStation = false
                    goal = ROUTE
                }
                "map.focus_poi" -> {
                    framesStation = false
                    goal = POI
                }
            }
            return recorder.call(method, payload)
        }

        private fun frameStation() {
            framesStation = true
            goal = station
        }

        /** `Map::attach_surface` (and `set_viewport` for a new padding): only the first frames the station unasked. */
        fun viewport() {
            if (!framed || framesStation) frameStation()
            framed = true
        }

        /** A pan or pinch: the traveller's own view. */
        fun pan() {
            framesStation = false
            goal = Goal(goal.east + 25.0, goal.north, goal.span * 2)
        }

        fun count(method: String) = recorder.count(method)
    }

    data class Goal(val east: Double, val north: Double, val span: Double)

    private val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
    private val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)

    private fun open(map: CameraMap, session: JsonCaller = FakeSession(), live: Boolean = false) =
        StationController(session, prefs = object : GuidancePrefsStore {
            override fun getLiveSensorsEnabled() = live
        }).also {
            it.map = map
            it.load(info, pois, Lang.Ja)
        }

    /** MapHost on a map's first attach: the surface adopts the viewport, then the opening view or the station. */
    private fun firstAttach(map: CameraMap, controller: StationController) {
        map.viewport()
        showOpeningView(map) { controller.onMapAttached() }
    }

    /** MapHost after a padding change: the map frames again what is still the station, then the controller. */
    private fun padding(map: CameraMap, controller: StationController) {
        map.viewport()
        controller.onViewportChanged()
    }

    private fun locateGoal(map: CameraMap, controller: StationController): Goal {
        controller.locate()
        return map.goal
    }

    @Test
    fun the_demo_blue_dot_survives_the_first_attach_and_later_padding() {
        val map = CameraMap(STATION)
        val controller = open(map)
        firstAttach(map, controller)
        padding(map, controller)
        padding(map, controller)
        assertEquals(PIN, map.goal)
        assertEquals("the same view as Locate", locateGoal(map, controller), map.goal)
        assertEquals(0, map.count("map.frame_station"))
    }

    @Test
    fun a_delayed_attach_still_opens_on_the_blue_dot() {
        val map = CameraMap(STATION)
        val controller = open(map)
        // The surface or the padding comes late: the controller works on meanwhile without moving the camera.
        controller.setLang(Lang.En)
        controller.onViewportChanged()
        firstAttach(map, controller)
        assertEquals(PIN, map.goal)
    }

    @Test
    fun a_new_station_opens_on_its_own_blue_dot() {
        val first = CameraMap(STATION)
        val firstController = open(first)
        firstAttach(first, firstController)
        first.pan()
        val second = CameraMap(Goal(80.0, -40.0, 500.0))
        val secondController = open(second)
        firstAttach(second, secondController)
        assertEquals(PIN, second.goal)
        assertFalse(firstController.onMapAttached())
    }

    @Test
    fun a_reattach_keeps_the_view_the_traveller_chose() {
        val map = CameraMap(STATION)
        val controller = open(map)
        firstAttach(map, controller)
        map.pan()
        val panned = map.goal
        // Surface recreated, app resumed, Compose recomposed: the host does not call it again, and it would refuse.
        map.viewport()
        assertFalse(controller.onMapAttached())
        padding(map, controller)
        assertEquals(panned, map.goal)
    }

    @Test
    fun a_gesture_or_camera_move_before_the_first_attach_drops_the_opening_view() {
        val map = CameraMap(STATION)
        val controller = open(map)
        controller.onUserGesture()
        firstAttach(map, controller)
        assertEquals(STATION, map.goal)

        val routed = CameraMap(STATION)
        val router = open(routed)
        router.directions(router.state.value.pois.first { it.poiId == "poi-cafe" })
        firstAttach(routed, router)
        // The previewed route is framed again for the room the viewport leaves, not the blue dot.
        padding(routed, router)
        assertEquals(ROUTE, routed.goal)
    }

    @Test
    fun without_a_fix_the_map_opens_on_the_whole_station() {
        val failing = FakeSession()
        val noPin = JsonCaller { method, payload -> if (method == "position.pin") error("no fix") else failing.call(method, payload) }
        val map = CameraMap(STATION)
        val controller = open(map, session = noPin)
        firstAttach(map, controller)
        assertEquals(STATION, map.goal)
        assertEquals(null, controller.state.value.here)

        val live = CameraMap(STATION)
        val liveController = open(live, live = true)
        firstAttach(live, liveController)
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
    }
}
