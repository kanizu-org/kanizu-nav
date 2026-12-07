package dev.kanizu.nav.state

import dev.kanizu.nav.core.CategoryChip
import dev.kanizu.nav.core.Estimate
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.map.MAX_OBSTACLES
import dev.kanizu.nav.map.obstaclesJson
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.boolean
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HonestyAndControlsTest {

    private class HonestyFakeSession : JsonCaller {
        val calls = mutableListOf<Pair<String, JsonObject?>>()
        var seq = 1L
        var nextZoneAmbiguous = false
        var nextRelocated = false
        var nextAccuracyM = 1.5
        var nextFloorLocked = true
        var nextFloorConfidence = 0.96

        override fun call(method: String, payload: String): String {
            val payloadObj = payload.takeIf { it.isNotBlank() }?.let { KnzJson.parseToJsonElement(it).jsonObject }
            calls += method to payloadObj
            return when (method) {
                "search.categories" -> """{"fence":{"package_generation":1,"overlay_revision":0},"has_zones":true,"chips":[{"id":"food","label":{"ja":"グルメ","en":"Food"},"icon_id":"shop","count":2}],"categories":[]}"""
                "search.query" -> """{"fence":{"package_generation":1,"overlay_revision":0},"hits":[
                    {"poi_id":"poi-z","level_id":"level-1f","category":"food","name":{"ja":"ぜっと店","en":"Zeta Cafe"},"walk_s":90.0,"walk_m":110.0,"zone_relation":"same_zone"},
                    {"poi_id":"poi-a","level_id":"level-1f","category":"food","name":{"ja":"あさひ店","en":"Alpha Bakery"},"walk_s":240.0,"walk_m":300.0,"zone_relation":"same_zone"}
                ]}"""
                "position.pin", "position.quick_pick" -> {
                    seq++
                    """{"estimate":{"seq":$seq,"tier":"manual","xyz":[10.0,20.0,0.0],"level_id":"level-1f","floor_short_name":"1F","accuracy_m":$nextAccuracyM,"floor_locked":$nextFloorLocked,"floor_confidence":$nextFloorConfidence,"relocated":$nextRelocated,"zone_ambiguous":$nextZoneAmbiguous}}"""
                }
                "position.confirm_zone" -> {
                    seq++
                    """{"estimate":{"seq":$seq,"tier":"manual","xyz":[10.0,20.0,0.0],"level_id":"level-1f","floor_short_name":"1F","accuracy_m":1.2,"floor_locked":true,"floor_confidence":0.99,"relocated":true,"zone_ambiguous":false}}"""
                }
                "position.confirm_floor" -> {
                    seq++
                    """{"estimate":{"seq":$seq,"tier":"manual","xyz":[10.0,20.0,0.0],"level_id":"level-2f","floor_short_name":"2F","accuracy_m":1.2,"floor_locked":true,"floor_confidence":0.99,"relocated":false,"zone_ambiguous":false}}"""
                }
                "position.quick_picks" -> """{"picks":[{"kind":"gate","node_id":100,"level_id":"level-1f","poi_id":"poi-exit","label_ja":"北改札","label_en":"North Gate"}]}"""
                "position.reset" -> "{}"
                "route.plan" -> """{"outcome":"route","duration_s":60.0,"distance_m":72.0,"step_free":true,"guidance":{"total_m":72.0,"points":[{"xyz":[0.0,0.0,0.0],"level":0},{"xyz":[72.0,0.0,0.0],"level":0}],"cumulative_m":[0.0,72.0],"steps":[{"level_id":"level-1f","distance_m":72.0,"instruction":{"ja":"直進","en":"Go straight"}}]}}"""
                "route.clear" -> """{"fence":{"package_generation":1,"overlay_revision":0}}"""
                else -> "{}"
            }
        }
    }

    private fun makeController(session: HonestyFakeSession, map: FakeMap): StationController {
        var clock = 1_000L
        return StationController(session, now = { clock += 500; clock }).also {
            it.map = map
            it.load(
                KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON),
                KnzJson.decodeFromString<List<Poi>>(POIS_JSON),
                Lang.En,
            )
        }
    }

    @Test
    fun estimate_decodes_all_pr_f9_fields_cleanly() {
        val raw = """{"seq":7,"tier":"radio","xyz":[1.0,2.0,0.0],"level_id":"level-1f","floor_short_name":"1F","accuracy_m":11.5,"heading_deg":45.0,"floor_locked":false,"floor_confidence":0.52,"relocated":true,"suggested_level_id":"level-2f","zone_ambiguous":true}"""
        val est = KnzJson.decodeFromString<Estimate>(raw)
        assertEquals(7L, est.seq)
        assertEquals("radio", est.tier)
        assertEquals(11.5, est.accuracyM, 1e-6)
        assertFalse(est.floorLocked)
        assertEquals(0.52, est.floorConfidence, 1e-6)
        assertTrue(est.relocated)
        assertEquals("level-2f", est.suggestedLevelId)
        assertTrue(est.zoneAmbiguous)
        assertEquals(PositionStatus.Ambiguous, PositionStatus.of(est))
    }

    @Test
    fun no_position_hides_walking_times_sorts_by_name_asks_for_start_and_locate_opens_dialog() {
        val session = HonestyFakeSession()
        val map = FakeMap()
        val controller = makeController(session, map)

        controller.clearPosition()
        assertEquals(PositionStatus.None, controller.state.value.positionStatus)
        assertFalse(controller.state.value.canUseCurrentLocation)
        assertNull(controller.state.value.here)
        assertTrue(session.calls.any { it.first == "position.reset" })

        // Category query omits rank_by_walking, strips walking times, and sorts by localized name.
        val foodChip = CategoryChip(id = "food", label = L10n("グルメ", "Food"), iconId = "shop", count = 2)
        controller.openCategory(foodChip)
        val catPayload = session.calls.last { it.first == "search.query" }.second!!
        assertNull("no-position category query must not send rank_by_walking", catPayload["rank_by_walking"])
        val catPhase = controller.state.value.phase as Phase.Results
        assertEquals(listOf("poi-a", "poi-z"), catPhase.results.map { it.poiId })
        assertTrue(catPhase.results.all { it.walkS == null && it.walkM == null && it.walkMinutes == null })

        // Search query omits rank_by_walking, strips walking times, and sorts by name.
        controller.openSearch()
        controller.setQuery("cafe")
        val searchPayload = session.calls.last { it.first == "search.query" }.second!!
        assertNull("no-position search query must not send rank_by_walking", searchPayload["rank_by_walking"])
        val searchPhase = controller.state.value.phase as Phase.Search
        assertEquals(listOf("poi-a", "poi-z"), searchPhase.results.map { it.poiId })
        assertTrue(searchPhase.results.all { it.walkMinutes == null })

        // Route preview asks for start point rather than silently routing from homePoiId.
        val plansBefore = session.calls.count { it.first == "route.plan" }
        val cafe = controller.state.value.pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        val preview = controller.state.value.phase as Phase.Preview
        assertTrue("route preview without position must ask for start", preview.needsOrigin)
        assertNull(preview.selected)
        assertEquals(plansBefore, session.calls.count { it.first == "route.plan" })

        // Locate with no position opens the No-position dialog instead of flying.
        val flyBefore = map.count("map.fly_to")
        controller.locate()
        assertTrue(controller.state.value.noPositionDialogOpen)
        assertEquals(flyBefore, map.count("map.fly_to"))

        // Opening Fix Sheet and picking a quick pick fixes position and automatically replans Preview!
        controller.openFixSheet()
        assertFalse(controller.state.value.noPositionDialogOpen)
        assertTrue(controller.state.value.fixSheetOpen)
        assertEquals(1, controller.state.value.quickPicks.size)
        controller.applyQuickPick(controller.state.value.quickPicks.first())
        assertNotNull(controller.state.value.here)
        assertFalse(controller.state.value.fixSheetOpen)
        val replanned = controller.state.value.phase as Phase.Preview
        assertFalse(replanned.needsOrigin)
        assertTrue(session.calls.count { it.first == "route.plan" } > plansBefore)
    }

    @Test
    fun zone_ambiguous_and_confirm_zone_and_relocated_fade_work_cleanly() {
        val session = HonestyFakeSession()
        val map = FakeMap()
        session.nextZoneAmbiguous = true
        session.nextRelocated = false
        val controller = makeController(session, map)

        assertEquals(PositionStatus.Ambiguous, controller.state.value.positionStatus)
        assertTrue(controller.state.value.here!!.zoneAmbiguous)
        assertEquals(0, controller.state.value.relocatedSeq)

        controller.openZoneDialog()
        assertTrue(controller.state.value.zoneDialogOpen)

        controller.confirmZone(paid = true)
        val zoneCall = session.calls.last { it.first == "position.confirm_zone" }.second!!
        assertTrue(zoneCall["paid"]!!.jsonPrimitive.boolean)
        assertFalse(controller.state.value.zoneDialogOpen)
        assertFalse(controller.state.value.here!!.zoneAmbiguous)
        assertEquals(PositionStatus.Locked, controller.state.value.positionStatus)
        assertEquals(1, controller.state.value.relocatedSeq)
        assertEquals(Str.zoneConfirmedToast, controller.state.value.toast?.text)
    }

    @Test
    fun compass_visibility_and_map_reset_north_work_in_2d_and_3d() {
        val session = HonestyFakeSession()
        val map = FakeMap()
        val controller = makeController(session, map)

        assertFalse(StationController.isCompassVisible(0.0, is3D = false))
        assertFalse(StationController.isCompassVisible(0.04, is3D = false))
        assertTrue(StationController.isCompassVisible(0.1, is3D = false))
        assertFalse(StationController.isCompassVisible(StationController.REST_AZIMUTH_3D, is3D = true))
        assertTrue(StationController.isCompassVisible(StationController.REST_AZIMUTH_3D + 0.1, is3D = true))

        controller.onGestureAzimuthDelta(0.7f)
        assertTrue(StationController.isCompassVisible(controller.state.value.cameraAzimuthRad, is3D = false))

        controller.resetNorth()
        assertEquals(1, map.count("map.reset_north"))
        assertEquals(0.0, controller.state.value.cameraAzimuthRad, 1e-6)
        assertEquals(Str.northUpShort, controller.state.value.toast?.text)

        controller.setMapMode(threeD = true)
        controller.onGestureAzimuthDelta(0.9f)
        controller.resetNorth()
        assertEquals(2, map.count("map.reset_north"))
        assertEquals(StationController.REST_AZIMUTH_3D, controller.state.value.cameraAzimuthRad, 1e-6)
    }

    @Test
    fun reset_north_after_a_tilt_gesture_into_3d_rests_at_the_3d_azimuth_and_hides_the_compass() {
        val session = HonestyFakeSession()
        val map = FakeMap()
        val controller = makeController(session, map)

        // Plan view by the button; a two-finger tilt then took the map into 3D and a twist turned it.
        controller.onGestureAzimuthDelta(0.6f)
        controller.resetNorth(is3D = true)
        assertEquals(StationController.REST_AZIMUTH_3D, controller.state.value.cameraAzimuthRad, 1e-6)
        assertFalse(StationController.isCompassVisible(controller.state.value.cameraAzimuthRad, is3D = true))

        // The controller now knows the map is in 3D: a later reset rests there too.
        controller.onGestureAzimuthDelta(0.6f)
        controller.resetNorth()
        assertEquals(StationController.REST_AZIMUTH_3D, controller.state.value.cameraAzimuthRad, 1e-6)
        assertEquals(2, map.count("map.reset_north"))
    }

    @Test
    fun reset_north_while_navigating_keeps_following_north_up_until_recentred() {
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session) { 1_000L }.also {
            it.map = map
            it.load(KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON), KnzJson.decodeFromString<List<Poi>>(POIS_JSON), Lang.Ja)
        }
        controller.directions(controller.state.value.pois.first { it.poiId == "poi-cafe" })
        controller.startNav()
        repeat(200) { controller.tick(0.2) } // round the corner, heading east
        assertNotNull("heading-up follow sends a bearing", map.last("map.fly_to")!!["azimuth_rad"])

        controller.resetNorth(is3D = true)
        val northUp = controller.state.value.phase as Phase.Navigating
        assertTrue("the camera still follows the traveller", northUp.following)
        assertFalse(northUp.headingUp)
        assertEquals(StationController.REST_AZIMUTH_3D, controller.state.value.cameraAzimuthRad, 1e-6)

        val flights = map.count("map.fly_to")
        repeat(3) { controller.tick(0.2) }
        assertTrue("following carries on", map.count("map.fly_to") > flights)
        val follow = map.last("map.fly_to")!!
        assertNull("no snap back to the walking direction", follow["azimuth_rad"])
        assertTrue(follow["follow"]!!.jsonPrimitive.boolean)

        controller.setFollowing(true)
        assertTrue((controller.state.value.phase as Phase.Navigating).headingUp)
        assertNotNull("recentre restores heading-up", map.last("map.fly_to")!!["azimuth_rad"])
    }

    @Test
    fun clear_location_asks_for_confirmation_before_dropping_the_fix() {
        val session = HonestyFakeSession()
        val map = FakeMap()
        val controller = makeController(session, map)
        controller.openFixSheet()

        controller.requestClearPosition()
        assertTrue(controller.state.value.clearPositionConfirmOpen)
        assertFalse("the confirmation replaces the fix sheet", controller.state.value.fixSheetOpen)
        assertNotNull("nothing is cleared before confirming", controller.state.value.here)

        controller.dismissClearPositionConfirm()
        assertFalse(controller.state.value.clearPositionConfirmOpen)
        assertNotNull(controller.state.value.here)
        assertFalse(session.calls.any { it.first == "position.reset" })

        controller.requestClearPosition()
        controller.confirmClearPosition()
        assertFalse(controller.state.value.clearPositionConfirmOpen)
        assertNull(controller.state.value.here)
        assertEquals(PositionStatus.None, controller.state.value.positionStatus)
        assertTrue(session.calls.any { it.first == "position.reset" })
    }

    @Test
    fun obstacles_json_respects_max_8_budget() {
        val tenRects = (0 until 10).map { i -> floatArrayOf(i * 10f, 0f, i * 10f + 8f, 40f) }
        val json = obstaclesJson(tenRects, density = 1f)
        val count = Regex("\"x\":").findAll(json).count()
        assertEquals(MAX_OBSTACLES, count)
    }
}
