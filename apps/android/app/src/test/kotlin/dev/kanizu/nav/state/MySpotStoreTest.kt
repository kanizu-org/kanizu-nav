package dev.kanizu.nav.state

import dev.kanizu.nav.core.CategoryChip
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.Level
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.sensors.SensorCollecting
import dev.kanizu.nav.sensors.TripRecording
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.double
import kotlinx.serialization.json.int
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

class MySpotStoreTest {

    @Test
    fun enforcesTenSpotsPerStationWithIndependentQuotasAndDuplicateUpdate() {
        val persistence = InMemoryMySpotPersistence()
        var seq = 0
        var clock = 1_700_000_000_000L
        val store = MySpotStore(persistence, now = { ++clock }, idGenerator = { "spot-${++seq}" })

        for (i in 1..MAX_SPOTS_PER_STATION) {
            val res = store.saveOrUpdate(
                stationId = "station-alpha",
                poiId = "poi-$i",
                levelId = "level-1f",
                eastM = i * 2.0,
                northM = i * -1.0,
                upM = 0.0,
                name = "Place $i",
            )
            assertTrue("spot #$i should save", res is SaveSpotResult.Saved)
        }
        assertEquals(MAX_SPOTS_PER_STATION, store.list("station-alpha").size)

        // 11th spot on the same station is rejected cleanly without dropping existing spots.
        val eleventh = store.saveOrUpdate(
            stationId = "station-alpha",
            poiId = "poi-11",
            levelId = "level-1f",
            eastM = 22.0,
            northM = -11.0,
            upM = 0.0,
            name = "Place 11",
        )
        assertEquals(SaveSpotResult.LimitReached(MAX_SPOTS_PER_STATION), eleventh)
        assertEquals(MAX_SPOTS_PER_STATION, store.list("station-alpha").size)
        assertNull(store.findByPoi("station-alpha", "poi-11"))
        assertNotNull(store.findByPoi("station-alpha", "poi-1"))

        // Duplicate poiId updates in place rather than duplicating or hitting the limit.
        val updated = store.saveOrUpdate(
            stationId = "station-alpha",
            poiId = "poi-1",
            levelId = "level-b1f",
            eastM = 3.0,
            northM = 4.0,
            upM = -6.0,
            name = "Place 1 Updated",
        )
        assertTrue(updated is SaveSpotResult.Updated)
        assertEquals(MAX_SPOTS_PER_STATION, store.list("station-alpha").size)
        assertEquals("Place 1 Updated", store.findByPoi("station-alpha", "poi-1")?.name)

        // Another station gets its own 10-spot quota.
        for (i in 1..MAX_SPOTS_PER_STATION) {
            val res = store.saveOrUpdate(
                stationId = "station-beta",
                poiId = null,
                levelId = "level-1f",
                eastM = i.toDouble(),
                northM = i.toDouble(),
                upM = 0.0,
                name = "Beta $i",
            )
            assertTrue(res is SaveSpotResult.Saved)
        }
        assertEquals(MAX_SPOTS_PER_STATION, store.list("station-beta").size)
        assertEquals(
            SaveSpotResult.LimitReached(MAX_SPOTS_PER_STATION),
            store.saveOrUpdate("station-beta", null, "level-1f", 99.0, 99.0, 0.0, "Beta 11"),
        )

        val bytes = persistence.rawJson.orEmpty().toByteArray(Charsets.UTF_8).size
        assertTrue("Serialized My Spots JSON should stay under 10 KB, was $bytes", bytes < 10 * 1024)
    }

    @Test
    fun enforcesFortyCharCapRenameAndRemovePersistenceAcrossFileReload() {
        val dir = Files.createTempDirectory("my_spots_test").toFile()
        try {
            val file = File(dir, "my_spots.json")
            val longJa = "  " + "あ".repeat(55) + "  "
            assertEquals(MAX_SPOT_NAME_LEN, sanitizeSpotName(longJa).codePointCount(0, sanitizeSpotName(longJa).length))

            val emoji = "\uD83C\uDF1F".repeat(45) // 🌟 (surrogate pair)
            val cleanEmoji = sanitizeSpotName(emoji)
            assertEquals(MAX_SPOT_NAME_LEN, cleanEmoji.codePointCount(0, cleanEmoji.length))

            val store1 = MySpotStore(FileMySpotPersistence(file), now = { 1000L }, idGenerator = { "spot-file-1" })
            val saved = store1.saveOrUpdate("station-alpha", "poi-cafe", "level-1f", 10.0, 20.0, 0.0, longJa)
            assertTrue(saved is SaveSpotResult.Saved)
            val savedSpot = (saved as SaveSpotResult.Saved).spot
            assertEquals(MAX_SPOT_NAME_LEN, savedSpot.name.codePointCount(0, savedSpot.name.length))

            val renamed = store1.rename("spot-file-1", "  " + "Meeting Spot ".repeat(5))
            assertNotNull(renamed)
            assertEquals(MAX_SPOT_NAME_LEN, renamed!!.name.codePointCount(0, renamed.name.length))

            // Reload from disk into a fresh store instance.
            val store2 = MySpotStore(FileMySpotPersistence(file))
            val reloaded = store2.findById("spot-file-1")
            assertNotNull(reloaded)
            assertEquals(renamed.name, reloaded!!.name)

            // Remove and verify persistence across a third reload.
            assertNotNull(store2.remove("spot-file-1"))
            val store3 = MySpotStore(FileMySpotPersistence(file))
            assertTrue(store3.list("station-alpha").isEmpty())
        } finally {
            dir.deleteRecursively()
        }
    }

    @Test
    fun stalePoiIdSurvivesPackageReloadAndRoutesAsOriginAndDestination() {
        val persistence = InMemoryMySpotPersistence()
        val store = MySpotStore(persistence, now = { 2000L }, idGenerator = { "spot-stale" })
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val infoV1 = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val poisV1 = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(infoV1, poisV1, Lang.En)

        // Save poi-cafe and rename it.
        val cafe = poisV1.first { it.poiId == "poi-cafe" }
        val saveRes = controller.toggleSavePoi(cafe)
        assertTrue(saveRes is SaveSpotResult.Saved)
        controller.renameMySpot("spot-stale", "Favourite Cafe")

        // Package refresh: poi-cafe disappears AND level-1f is replaced by level-1f-v2 (same elevation zM = 0.0).
        val infoV2 = PackageInfo(
            stationId = infoV1.stationId,
            name = infoV1.name,
            generation = 2,
            schemaVersion = "1.2",
            levels = listOf(
                Level("level-b1f-v2", floor = 0, name = L10n("B1F", "B1F"), shortName = "B1F", ordinal = -1, zM = -6.0),
                Level("level-1f-v2", floor = 1, name = L10n("1F", "1F"), shortName = "1F", ordinal = 0, zM = 0.0),
            ),
            floors = listOf(
                FloorGroup("level-b1f-v2", listOf("level-b1f-v2"), "B1F", -6.0),
                FloorGroup("level-1f-v2", listOf("level-1f-v2"), "1F", 0.0),
            ),
        )
        val poisV2 = listOf(
            Poi(poiId = "poi-exit", name = L10n("南口", "South Exit"), category = "exit", levelId = "level-1f-v2", nodeId = 1, xyz = listOf(0.0, 0.0, 0.0)),
        )
        controller.load(infoV2, poisV2, Lang.En)

        // Spot survived reload and degraded cleanly to a coordinate point on nearest elevation level-1f-v2.
        val spots = controller.state.value.mySpots
        assertEquals(1, spots.size)
        val resolved = spots.first()
        assertNull(resolved.poi)
        assertTrue(resolved.isStalePoiFallback)
        assertEquals("Favourite Cafe", resolved.spot.name)
        assertEquals("level-1f-v2", resolved.resolvedLevelId)
        assertEquals(40.0, resolved.eastM, 1e-6)
        assertEquals(30.0, resolved.northM, 1e-6)

        // Tapping the spot opens Phase.Designated with saved name and coordinates (no crash!).
        controller.openSavedSpot("spot-stale")
        val designated = controller.state.value.phase as? Phase.Designated
        assertNotNull(designated)
        assertEquals("Favourite Cafe", designated!!.point.label)
        assertEquals("level-1f-v2", designated.point.levelId)

        // Routable as DESTINATION using coordinates (x, y, level_id).
        session.calls.clear()
        controller.routeToSavedSpot("spot-stale")
        val destPlan = session.calls.lastOrNull { it.first == "route.plan" }?.second
        assertNotNull(destPlan)
        val toObj = destPlan!!["to"]!!.jsonObject
        assertEquals(40.0, toObj["x"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(30.0, toObj["y"]!!.jsonPrimitive.double, 1e-6)
        assertEquals("level-1f-v2", toObj["level_id"]!!.jsonPrimitive.content)

        // Routable as ORIGIN using coordinates (x, y, level_id).
        session.calls.clear()
        controller.startFromSavedSpot("spot-stale")
        controller.selectPoi("poi-exit")
        val originPlan = session.calls.lastOrNull { it.first == "route.plan" }?.second
        assertNotNull(originPlan)
        val fromObj = originPlan!!["from"]!!.jsonObject
        assertEquals(40.0, fromObj["x"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(30.0, fromObj["y"]!!.jsonPrimitive.double, 1e-6)
        assertEquals("level-1f-v2", fromObj["level_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun emitsStarMarkersViaSetMarkersWithoutClobberingCategoryResultPins() {
        val persistence = InMemoryMySpotPersistence()
        val store = MySpotStore(persistence, now = { 3000L }, idGenerator = { "spot-star-1" })
        val session = FakeSession(
            searchHitsJson = """{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"cafe","level_id":"level-1f","node_id":3,"xyz":[40.0,30.0,0.0]}]}""",
        )
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.toggleSavePoi(cafe)

        // Open a category so result pins are pushed via map.set_result_set.
        controller.openCategory(CategoryChip(id = "cafe", label = L10n("カフェ", "Cafe"), iconId = "poi_default_shop", count = 1, isQuick = true))

        val lastResultSet = map.calls.lastOrNull { it.first == "map.set_result_set" }?.second
        assertNotNull(lastResultSet)
        val resultPoiIds = lastResultSet!!["poi_ids"]!!.jsonArray.map { it.jsonPrimitive.content }
        assertEquals(listOf("poi-cafe"), resultPoiIds)

        val lastMarkers = map.calls.lastOrNull { it.first == "map.set_markers" }?.second
        assertNotNull(lastMarkers)
        val markers = lastMarkers!!["markers"]!!.jsonArray
        assertEquals(1, markers.size)
        val star = markers[0].jsonObject
        assertEquals(StationController.MARKER_SAVED_SPOT_BASE, star["id"]!!.jsonPrimitive.int)
        assertEquals("saved_spot", star["class"]!!.jsonPrimitive.content)
        assertEquals("level-1f", star["level_id"]!!.jsonPrimitive.content)
        assertEquals(40.0, star["east_m"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(30.0, star["north_m"]!!.jsonPrimitive.double, 1e-6)

        // Tapping the star marker opens the saved spot cleanly.
        controller.onMarkerTap(StationController.MARKER_SAVED_SPOT_BASE)
        val detail = controller.state.value.phase as? Phase.Detail
        assertNotNull(detail)
        assertEquals("poi-cafe", detail!!.poi.poiId)
    }

    private class FakeSensors : SensorCollecting {
        override var isActive: Boolean = false
            private set
        override fun start() { isActive = true }
        override fun stop() { isActive = false }
    }

    private class FakeRecorder : TripRecording {
        override var isRecording: Boolean = false
            private set
        override fun start(stationId: String, packageGeneration: Int) { isRecording = true }
        override fun stop(): File? {
            isRecording = false
            return null
        }
        override fun recordSensors(payload: JsonObject) {}
        override fun recordPin(levelId: String, timestampMs: Long) {}
        override fun recordConfirmFloor(levelId: String, timestampMs: Long) {}
    }

    @Test
    fun openMySpotsDuringNavigatingEndsNavTearsDownSensorsAndClearsRoute() {
        val sensors = FakeSensors()
        val recorder = FakeRecorder()
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(
            session = session,
            sensorCollector = sensors,
            tripRecorder = recorder,
        ).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)
        controller.setLiveSensorsEnabled(true)
        controller.setTripRecordingEnabled(true)
        // Live mode drops the demo start point: the traveller pins where they are.
        controller.pinByHand(map)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.directions(cafe)
        controller.startNav()
        assertTrue(controller.state.value.phase is Phase.Navigating)
        assertTrue(sensors.isActive)
        assertTrue(recorder.isRecording)

        controller.openMySpots()

        assertEquals(Phase.MySpots, controller.state.value.phase)
        assertEquals(1, session.count("nav.end"))
        assertEquals(1, session.count("route.clear"))
        assertFalse(sensors.isActive)
        assertFalse(recorder.isRecording)
        assertEquals("plan_2d", map.calls.last { it.first == "map.set_mode" }.second!!["mode"]!!.jsonPrimitive.content)
    }

    @Test
    fun starPinTapDuringNavigatingIsIgnoredUnlessTeleportArmed() {
        var seq = 0
        val store = MySpotStore(InMemoryMySpotPersistence(), now = { 4000L + seq }, idGenerator = { "spot-${++seq}" })
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.toggleSavePoint(PickedPoint(x = 12.0, y = 18.0, levelId = "level-b1f", floorShortName = "B1F", label = "Locker Corner"))
        val coordMarkerId = controller.state.value.markers.first { it.kind == MarkerKind.SavedSpot }.id

        controller.directions(cafe)
        controller.startNav()
        assertTrue(controller.state.value.phase is Phase.Navigating)
        val pinsBefore = session.count("position.pin")

        // Accidental star tap during Navigating (teleportArmed == false) is ignored.
        controller.onMarkerTap(coordMarkerId)
        assertTrue(controller.state.value.phase is Phase.Navigating)
        assertEquals(0, session.count("nav.end"))
        assertEquals(0, session.count("route.clear"))
        assertEquals(pinsBefore, session.count("position.pin"))

        // Fix Sheet teleport armed during Navigating pins at the star's coordinates, disarms, and keeps Navigating.
        controller.startMapTeleportFromFixSheet()
        assertTrue(controller.state.value.teleportArmed)
        controller.onMarkerTap(coordMarkerId)

        assertTrue(controller.state.value.phase is Phase.Navigating)
        assertFalse(controller.state.value.teleportArmed)
        assertEquals(pinsBefore + 1, session.count("position.pin"))
        val pinAt = session.last("position.pin")!!["at"]!!.jsonObject
        assertEquals(12.0, pinAt["x"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(18.0, pinAt["y"]!!.jsonPrimitive.double, 1e-6)
        assertEquals("level-b1f", pinAt["level_id"]!!.jsonPrimitive.content)
        assertEquals(Str.teleportedToast, controller.state.value.toast?.text)
    }

    @Test
    fun starPinTapDuringPreviewClearsRouteBeforeOpeningDetailOrDesignated() {
        var seq = 0
        val store = MySpotStore(InMemoryMySpotPersistence(), now = { 5000L + seq }, idGenerator = { "spot-${++seq}" })
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.toggleSavePoi(cafe)
        controller.toggleSavePoint(PickedPoint(x = 12.0, y = 18.0, levelId = "level-b1f", floorShortName = "B1F", label = "Bench"))
        val poiMarkerId = controller.state.value.markers.first { it.spotId == "spot-1" }.id
        val coordMarkerId = controller.state.value.markers.first { it.spotId == "spot-2" }.id

        // Tapping a coordinate star during Preview clears the preview route and focuses level by level_id (N3).
        controller.directions(cafe)
        assertTrue(controller.state.value.phase is Phase.Preview)
        controller.onMarkerTap(coordMarkerId)

        assertEquals(1, session.count("route.clear"))
        assertEquals("plan_2d", map.calls.last { it.first == "map.set_mode" }.second!!["mode"]!!.jsonPrimitive.content)
        val designated = controller.state.value.phase as? Phase.Designated
        assertNotNull(designated)
        assertEquals("level-b1f", designated!!.point.levelId)
        val lastFloorCall = map.calls.last { it.first == "map.set_floor" }.second!!
        assertEquals("level-b1f", lastFloorCall["level_id"]!!.jsonPrimitive.content)
        assertNull(lastFloorCall["floor"])

        // Tapping a live POI star during Preview also clears the preview route before opening Detail.
        controller.directions(cafe)
        assertTrue(controller.state.value.phase is Phase.Preview)
        controller.onMarkerTap(poiMarkerId)

        assertEquals(2, session.count("route.clear"))
        val detail = controller.state.value.phase as? Phase.Detail
        assertNotNull(detail)
        assertEquals("poi-cafe", detail!!.poi.poiId)
    }

    @Test
    fun starPinTapDuringPickOnMapAppliesEndpointWithoutDestroyingPreviewFlow() {
        var seq = 0
        val store = MySpotStore(InMemoryMySpotPersistence(), now = { 6000L + seq }, idGenerator = { "spot-${++seq}" })
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.toggleSavePoint(PickedPoint(x = 12.0, y = 18.0, levelId = "level-b1f", floorShortName = "B1F", label = "Meeting Bench"))
        val coordMarkerId = controller.state.value.markers.first { it.kind == MarkerKind.SavedSpot }.id

        controller.directions(cafe)
        controller.editEndpoint(RouteEndpointSlot.Origin)
        controller.beginMapPick()
        assertTrue(controller.state.value.phase is Phase.PickOnMap)

        session.calls.clear()
        controller.onMarkerTap(coordMarkerId)

        val preview = controller.state.value.phase as? Phase.Preview
        assertNotNull("Star tap in PickOnMap should apply endpoint and return to Preview", preview)
        val origin = preview!!.origin as? RouteEndpoint.Picked
        assertNotNull(origin)
        assertEquals(12.0, origin!!.point.x, 1e-6)
        assertEquals(18.0, origin.point.y, 1e-6)
        assertEquals("level-b1f", origin.point.levelId)
        assertEquals(RouteEndpoint.Place(cafe), preview.destination)
        val planFrom = session.last("route.plan")!!["from"]!!.jsonObject
        assertEquals(12.0, planFrom["x"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(18.0, planFrom["y"]!!.jsonPrimitive.double, 1e-6)
        assertEquals("level-b1f", planFrom["level_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun starPinTapWhileTeleportArmedPinsPositionAndKeepsActivePhase() {
        var seq = 0
        val store = MySpotStore(InMemoryMySpotPersistence(), now = { 7000L + seq }, idGenerator = { "spot-${++seq}" })
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.toggleSavePoi(cafe)
        controller.toggleSavePoint(PickedPoint(x = 12.0, y = 18.0, levelId = "level-b1f", floorShortName = "B1F", label = "Stairs Landing"))
        val poiMarkerId = controller.state.value.markers.first { it.spotId == "spot-1" }.id
        val coordMarkerId = controller.state.value.markers.first { it.spotId == "spot-2" }.id

        // Coordinate-only star tap while teleportArmed in Browse pins coordinates and stays in Browse.
        controller.armTeleport(true)
        controller.onMarkerTap(coordMarkerId)
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertFalse(controller.state.value.teleportArmed)
        val coordPin = session.last("position.pin")!!["at"]!!.jsonObject
        assertEquals(12.0, coordPin["x"]!!.jsonPrimitive.double, 1e-6)
        assertEquals(18.0, coordPin["y"]!!.jsonPrimitive.double, 1e-6)
        assertEquals("level-b1f", coordPin["level_id"]!!.jsonPrimitive.content)

        // Live POI star tap while teleportArmed in Browse pins poi_id and stays in Browse.
        controller.armTeleport(true)
        controller.onMarkerTap(poiMarkerId)
        assertEquals(Phase.Browse, controller.state.value.phase)
        assertFalse(controller.state.value.teleportArmed)
        val poiPin = session.last("position.pin")!!["at"]!!.jsonObject
        assertEquals("poi-cafe", poiPin["poi_id"]!!.jsonPrimitive.content)
    }

    @Test
    fun backFromDetailAndDesignatedOpenedFromMySpotsReturnsToMySpots() {
        var seq = 0
        val store = MySpotStore(InMemoryMySpotPersistence(), now = { 8000L + seq }, idGenerator = { "spot-${++seq}" })
        val session = FakeSession()
        val map = FakeMap()
        val controller = StationController(session = session, mySpotsStore = store).apply { this.map = map }

        val info = KnzJson.decodeFromString<PackageInfo>(PACKAGE_INFO_JSON)
        val pois = KnzJson.decodeFromString<List<Poi>>(POIS_JSON)
        controller.load(info, pois, Lang.En)

        val cafe = pois.first { it.poiId == "poi-cafe" }
        controller.toggleSavePoi(cafe)
        controller.toggleSavePoint(PickedPoint(x = 12.0, y = 18.0, levelId = "level-b1f", floorShortName = "B1F", label = "Bench"))

        controller.openMySpots()
        assertEquals(Phase.MySpots, controller.state.value.phase)

        // POI spot opened from MySpots -> back returns to MySpots.
        controller.openSavedSpot("spot-1")
        assertTrue(controller.state.value.phase is Phase.Detail)
        assertTrue(controller.back())
        assertEquals(Phase.MySpots, controller.state.value.phase)

        // Coordinate spot opened from MySpots -> back returns to MySpots.
        controller.openSavedSpot("spot-2")
        assertTrue(controller.state.value.phase is Phase.Designated)
        assertTrue(controller.back())
        assertEquals(Phase.MySpots, controller.state.value.phase)

        // Back from MySpots returns to Browse.
        assertTrue(controller.back())
        assertEquals(Phase.Browse, controller.state.value.phase)

        // Opened from Browse -> back returns to Browse (not MySpots).
        controller.openSavedSpot("spot-1")
        assertTrue(controller.state.value.phase is Phase.Detail)
        assertTrue(controller.back())
        assertEquals(Phase.Browse, controller.state.value.phase)
    }
}
