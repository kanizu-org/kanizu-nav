package dev.kanizu.nav.state

import dev.kanizu.nav.core.DoorHint
import dev.kanizu.nav.core.FloorGroup
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.Level
import dev.kanizu.nav.core.LevelRef
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.TransitionState
import dev.kanizu.nav.ui.compactBannerOmittedSummary
import dev.kanizu.nav.ui.transitionDoorHintText
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * Verifies Android-side connector metadata resolution from verified `.knznav` `3d/connector_views.json`:
 * - Authored door bearings resolve independently of whether 3D PiP has ever drawn (direct compact entry).
 * - Explicit graph `door.exit` always takes precedence over bearings.
 * - Real stops stay distinct from express pass-through floors (`view-stop` vs `express`).
 * - Wrong-stop, rotation bearings, descending transitions, datum-absolute `frame.z`, and clean invalidation.
 */
class ConnectorMetadataTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private val wireJson = Json { ignoreUnknownKeys = true }

    private fun sampleStation(anchorElevM: Double = 0.0): PackageInfo = PackageInfo(
        stationId = "sample-interchange",
        schemaVersion = "1.4",
        generation = 1,
        levels = listOf(
            Level(levelId = "level-b1f", shortName = "B1F", ordinal = -1, zM = -6.0 + anchorElevM, floor = 0),
            Level(levelId = "level-1f", shortName = "1F", ordinal = 0, zM = 0.0 + anchorElevM, floor = 1),
            Level(levelId = "level-2f", shortName = "2F", ordinal = 1, zM = 6.0 + anchorElevM, floor = 2),
            Level(levelId = "level-3f", shortName = "3F", ordinal = 2, zM = 11.0 + anchorElevM, floor = 3),
        ),
        floors = listOf(
            FloorGroup(shortName = "B1F", zM = -6.0 + anchorElevM, canonicalLevelId = "level-b1f", levelIds = listOf("level-b1f")),
            FloorGroup(shortName = "1F", zM = 0.0 + anchorElevM, canonicalLevelId = "level-1f", levelIds = listOf("level-1f")),
            FloorGroup(shortName = "2F", zM = 6.0 + anchorElevM, canonicalLevelId = "level-2f", levelIds = listOf("level-2f")),
            FloorGroup(shortName = "3F", zM = 11.0 + anchorElevM, canonicalLevelId = "level-3f", levelIds = listOf("level-3f")),
        ),
    )

    private fun writeSyntheticPackage(
        name: String,
        connectorViewsJson: String?,
        anchorElevM: Double = 0.0,
    ): File {
        val file = tmp.newFile(name)
        ZipOutputStream(file.outputStream()).use { z ->
            val entriesField = if (connectorViewsJson != null) {
                """"entries":{"connector_views":"3d/connector_views.json"}"""
            } else {
                """"entries":{}"""
            }
            val manifest = """{"schema_version":"1.4","anchor":{"elev_m":$anchorElevM},$entriesField}"""
            z.putNextEntry(ZipEntry("manifest.json"))
            z.write(manifest.toByteArray())
            z.closeEntry()
            if (connectorViewsJson != null) {
                z.putNextEntry(ZipEntry("3d/connector_views.json"))
                z.write(connectorViewsJson.toByteArray())
                z.closeEntry()
            }
        }
        return file
    }

    private fun bearingConnectorViewsJson(
        include2fStop: Boolean = true,
        exitBearingDeg: Float = 90f,
        frameZ: String? = null,
        zOffset: Double = 0.0,
    ): String {
        val stops = buildList {
            add("""{"level_id":"level-b1f","ordinal":-1,"z_m":${-6.0 + zOffset},"door_bearing_deg":270}""")
            add("""{"level_id":"level-1f","ordinal":0,"z_m":${0.0 + zOffset},"door_bearing_deg":270}""")
            if (include2fStop) {
                add("""{"level_id":"level-2f","ordinal":1,"z_m":${6.0 + zOffset},"door_bearing_deg":270}""")
            }
            add("""{"level_id":"level-3f","ordinal":2,"z_m":${11.0 + zOffset},"door_bearing_deg":$exitBearingDeg}""")
        }.joinToString(",")
        val frameField = frameZ?.let { ""","frame":{"z":"$it"}""" } ?: ""
        return """{"schema_version":1,"coordinate_frame":"local_z_up_m"$frameField,"views":[{"asset_id":"ev-a","kind":"elevator","stops":[$stops]}]}"""
    }

    @Test
    fun bearing_only_package_resolves_rear_doors_en_and_ja_without_pip() {
        val pkg = writeSyntheticPackage("bearing.knznav", bearingConnectorViewsJson(include2fStop = true, exitBearingDeg = 90f))
        val index = ConnectorViewsIndex.loadFromPackage(pkg)
        val station = sampleStation()
        val transition = TransitionState(
            assetId = "ev-a",
            kind = "elevator",
            direction = "up",
            from = LevelRef(levelId = "level-1f", shortName = "1F"),
            to = LevelRef(levelId = "level-3f", shortName = "3F"),
            stage = "approach",
            door = null,
            stops = listOf("B1F", "1F", "2F", "3F"),
        )

        val resolved = resolveTransitionMetadata(transition, station, index)
        assertEquals("rear", resolved.exitDoorSide)
        assertEquals(270f, resolved.boardDoorDeg)
        assertEquals(90f, resolved.exitDoorDeg)
        assertEquals("Rear doors open", transitionDoorHintText(resolved, Lang.En))
        assertEquals("後ろのドアが開きます", transitionDoorHintText(resolved, Lang.Ja))
        assertEquals(listOf("1F", "2F", "3F"), resolved.stops.map { it.shortName })
        assertTrue(resolved.stops.all { it.isStop })

        // Merged compact summary carries bearing-derived door hint in both EN and JA.
        val enSummary = compactBannerOmittedSummary("中央EV", null, resolved, Lang.En)!!
        assertTrue(enSummary.contains("Rear doors open"))
        assertTrue(enSummary.contains("1F 2F 3F"))
        val jaSummary = compactBannerOmittedSummary(null, null, resolved, Lang.Ja)!!
        assertTrue(jaSummary.contains("後ろのドアが開きます"))
        assertTrue(jaSummary.contains("1F 2F 3F"))
    }

    @Test
    fun explicit_graph_door_exit_takes_precedence_over_authored_bearings() {
        val index = ConnectorViewsIndex.parseJson(bearingConnectorViewsJson(include2fStop = true, exitBearingDeg = 90f))
        val transition = TransitionState(
            assetId = "ev-a",
            kind = "elevator",
            direction = "up",
            from = LevelRef(levelId = "level-1f", shortName = "1F"),
            to = LevelRef(levelId = "level-3f", shortName = "3F"),
            stage = "approach",
            door = DoorHint(entry = "front", exit = "left"),
            stops = listOf("1F", "2F", "3F"),
        )
        val resolved = resolveTransitionMetadata(transition, sampleStation(), index)
        assertEquals("left", resolved.exitDoorSide)
        assertEquals("Left doors open", transitionDoorHintText(resolved, Lang.En))
        assertEquals("左のドアが開きます", transitionDoorHintText(resolved, Lang.Ja))
    }

    @Test
    fun view_stop_vs_express_preserves_real_stops_distinct_from_pass_through() {
        val station = sampleStation()
        // Both variants have 2F removed from graph edges, so TransitionState.stops omits 2F.
        val transitionNo2fGraph = TransitionState(
            assetId = "ev-a",
            kind = "elevator",
            direction = "up",
            from = LevelRef(levelId = "level-1f", shortName = "1F"),
            to = LevelRef(levelId = "level-3f", shortName = "3F"),
            stage = "approach",
            door = null,
            stops = listOf("B1F", "1F", "3F"),
        )

        // view-stop: 2F authored in connector_views.json stops[] -> real stop (isStop=true).
        val viewStopIndex = ConnectorViewsIndex.loadFromPackage(
            writeSyntheticPackage("view-stop.knznav", bearingConnectorViewsJson(include2fStop = true)),
        )
        val viewStopResolved = resolveTransitionMetadata(transitionNo2fGraph, station, viewStopIndex)
        assertEquals("rear", viewStopResolved.exitDoorSide)
        assertEquals(listOf("1F" to true, "2F" to true, "3F" to true), viewStopResolved.stops.map { it.shortName to it.isStop })
        assertTrue(viewStopResolved.passThroughStops.isEmpty())
        assertEquals("1F 2F 3F", resolvedStopsSummaryText(viewStopResolved.stops, Lang.En))

        // express: 2F omitted from connector_views.json stops[] -> pass-through (isStop=false).
        val expressIndex = ConnectorViewsIndex.loadFromPackage(
            writeSyntheticPackage("express.knznav", bearingConnectorViewsJson(include2fStop = false)),
        )
        val expressResolved = resolveTransitionMetadata(transitionNo2fGraph, station, expressIndex)
        assertEquals("rear", expressResolved.exitDoorSide)
        assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), expressResolved.stops.map { it.shortName to it.isStop })
        assertEquals(listOf("1F", "3F"), expressResolved.realStops.map { it.shortName })
        assertEquals(listOf("2F"), expressResolved.passThroughStops.map { it.shortName })

        // Localized summaries keep real stops separate from pass-through.
        assertEquals("1F 3F · Passes 2F", resolvedStopsSummaryText(expressResolved.stops, Lang.En))
        assertEquals("1F 3F · 通過: 2F", resolvedStopsSummaryText(expressResolved.stops, Lang.Ja))
        assertEquals("2F (no stop)", TransitionStopStrings.passThroughChip("2F").get(Lang.En))
        assertEquals("2F（通過）", TransitionStopStrings.passThroughChip("2F").get(Lang.Ja))
    }

    @Test
    fun bearing_rotation_variants_descending_wrong_stop_datum_z_and_invalidation() {
        val station = sampleStation(anchorElevM = 25.0)
        // Datum-absolute tp_m elevations with anchor_elev_m = 25.0 still align with floors and resolve bearings.
        val pkg = writeSyntheticPackage(
            "datum-tp.knznav",
            bearingConnectorViewsJson(include2fStop = true, exitBearingDeg = 0f, frameZ = "tp_m", zOffset = 25.0),
            anchorElevM = 25.0,
        )
        val index = ConnectorViewsIndex.loadFromPackage(pkg)
        // 270 -> 0 => +90 deg => "right"
        val rightTr = TransitionState(
            assetId = "ev-a",
            kind = "elevator",
            direction = "up",
            from = LevelRef(levelId = "level-1f", shortName = "1F"),
            to = LevelRef(levelId = "level-3f", shortName = "3F"),
            stage = "wrong_stop",
            observedStop = LevelRef(levelId = "level-2f", shortName = "2F"),
            door = null,
            stops = listOf("1F", "2F", "3F"),
        )
        val rightResolved = resolveTransitionMetadata(rightTr, station, index)
        assertEquals("right", rightResolved.exitDoorSide)
        assertEquals("Right doors open", transitionDoorHintText(rightResolved, Lang.En))
        val enWrong = compactBannerOmittedSummary(null, null, rightResolved, Lang.En)!!
        assertTrue(enWrong.contains("This is 2F"))
        assertTrue(enWrong.contains("Right doors open"))

        // Descending 3F (0 deg) -> 1F (270 deg) => +270 deg => "left"
        val downTr = rightTr.copy(
            direction = "down",
            from = LevelRef(levelId = "level-3f", shortName = "3F"),
            to = LevelRef(levelId = "level-1f", shortName = "1F"),
            stage = "riding",
            observedStop = null,
        )
        val downResolved = resolveTransitionMetadata(downTr, station, index)
        assertEquals("left", downResolved.exitDoorSide)
        assertEquals(listOf("1F", "2F", "3F"), downResolved.stops.map { it.shortName })

        // Same bearing (270 -> 270) => "front"
        val frontTr = rightTr.copy(to = LevelRef(levelId = "level-2f", shortName = "2F"), observedStop = null)
        assertEquals("front", resolveTransitionMetadata(frontTr, station, index).exitDoorSide)

        // Invalidation: switching connector asset or package without connector_views clears stale door hint immediately.
        val otherConnector = rightTr.copy(assetId = "ev-other")
        assertNull(resolveTransitionMetadata(otherConnector, station, index).exitDoorSide)
        val emptyPkg = writeSyntheticPackage("no-views.knznav", null)
        val emptyIndex = ConnectorViewsIndex.loadFromPackage(emptyPkg)
        assertNull(resolveTransitionMetadata(rightTr, station, emptyIndex).exitDoorSide)

        // Non-elevator transition without views/stops keeps empty stops and null door hint.
        val stairs = TransitionState(
            assetId = "st-1",
            kind = "stairs",
            direction = "up",
            from = LevelRef(levelId = "level-1f", shortName = "1F"),
            to = LevelRef(levelId = "level-2f", shortName = "2F"),
            stage = "approach",
        )
        val stairsResolved = resolveTransitionMetadata(stairs, station, index)
        assertNull(stairsResolved.exitDoorSide)
        assertTrue(stairsResolved.stops.isEmpty())
        assertNotNull(stairsResolved.transition)
    }

    private fun writeZipEntries(name: String, entries: Map<String, String>): File {
        val file = tmp.newFile(name)
        ZipOutputStream(file.outputStream()).use { z ->
            for ((k, v) in entries) {
                z.putNextEntry(ZipEntry(k))
                z.write(v.toByteArray(Charsets.UTF_8))
                z.closeEntry()
            }
        }
        return file
    }

    @Test
    fun manifest_fallback_omitted_null_custom_path_duplicate_first_wins_and_coordinate_frame() {
        val station = sampleStation()
        val tr = TransitionState(
            assetId = "ev-a",
            kind = "elevator",
            direction = "up",
            from = LevelRef("level-1f", "1F"),
            to = LevelRef("level-3f", "3F"),
            stage = "approach",
        )
        val cv = bearingConnectorViewsJson(include2fStop = true, exitBearingDeg = 90f)

        // 1. Omitted manifest.entries.connector_views falls back to archive 3d/connector_views.json.
        val omitted = writeZipEntries(
            "omitted.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{}}""",
                "3d/connector_views.json" to cv,
            ),
        )
        val omittedIdx = ConnectorViewsIndex.loadFromPackage(omitted)
        assertEquals("rear", resolveTransitionMetadata(tr, station, omittedIdx).exitDoorSide)

        // 2. Explicit JSON null manifest.entries.connector_views falls back to archive 3d/connector_views.json.
        val nullEntry = writeZipEntries(
            "null-entry.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"connector_views":null}}""",
                "3d/connector_views.json" to cv,
            ),
        )
        val nullIdx = ConnectorViewsIndex.loadFromPackage(nullEntry)
        assertEquals("rear", resolveTransitionMetadata(tr, station, nullIdx).exitDoorSide)

        // 3. Custom manifest.entries.connector_views path loads cleanly.
        val custom = writeZipEntries(
            "custom-path.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"connector_views":"custom/views.json"}}""",
                "custom/views.json" to cv,
            ),
        )
        assertEquals("rear", resolveTransitionMetadata(tr, station, ConnectorViewsIndex.loadFromPackage(custom)).exitDoorSide)

        // 4. First-wins duplicate asset_id (matches Rust or_insert).
        val dupJson = """{"schema_version":1,"coordinate_frame":"local_z_up_m","views":[""" +
            """{"asset_id":"ev-a","kind":"elevator","stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":90}]},""" +
            """{"asset_id":"ev-a","kind":"elevator","stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":270}]}""" +
            """]}"""
        val dupIdx = ConnectorViewsIndex.parseJson(dupJson)
        assertEquals("rear", resolveTransitionMetadata(tr, station, dupIdx).exitDoorSide)

        // 5. Non-standard coordinate_frame rejected; null coordinate_frame accepted (optional per Rust).
        val badFrame = cv.replace("local_z_up_m", "gltf_y_up_m")
        assertTrue(ConnectorViewsIndex.parseJson(badFrame).byAssetId.isEmpty())
        val nullFrame = cv.replace("\"local_z_up_m\"", "null")
        assertEquals("rear", resolveTransitionMetadata(tr, station, ConnectorViewsIndex.parseJson(nullFrame)).exitDoorSide)
    }

    @Test
    fun graph_only_v1_4_bearings_anonymous_links_direction_and_by_level_pair() {
        val station = sampleStation()
        val manifestLevels = """"levels":[{"id":"level-1f","short_name":"1F","ordinal":0,"z_m":0.0},{"id":"level-2f","short_name":"2F","ordinal":1,"z_m":6.0},{"id":"level-3f","short_name":"3F","ordinal":2,"z_m":11.0}]"""

        // 1. Named elevator with downward-authored graph edge (from=3F start=0 deg, to=1F end=270 deg),
        //    plus walk edges with via arrays that the narrow streaming reader skips.
        val namedGraph = """{
            "nodes":[
                {"id":1,"level_id":"level-1f","kind":"walk","xyz":[0,0,0]},
                {"id":2,"level_id":"level-1f","kind":"elevator","xyz":[10,10,0]},
                {"id":3,"level_id":"level-3f","kind":"elevator","xyz":[10,10,11]},
                {"id":4,"level_id":"level-3f","kind":"walk","xyz":[20,10,11]}
            ],
            "edges":[
                {"id":10,"from":1,"to":2,"cost_m":14.1,"via":[[5,5,0]],"width_m":3.0},
                {"id":11,"from":3,"to":2,"connector":"elevator","asset_id":"ev-down-authored","start_bearing_deg":360.0,"end_bearing_deg":-90.0,"step_free":true},
                {"id":12,"from":3,"to":4,"cost_m":10.0}
            ]
        }"""
        val namedPkg = writeZipEntries(
            "graph-named.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"network_graph":"network/graph.json"},$manifestLevels}""",
                "network/graph.json" to namedGraph,
            ),
        )
        val namedIdx = ConnectorViewsIndex.loadFromPackage(namedPkg, station)
        // Going UP 1F (270 deg) -> 3F (0 deg) => +90 deg => "right"
        val trUp = TransitionState(assetId = "ev-down-authored", kind = "elevator", direction = "up", from = LevelRef("level-1f", "1F"), to = LevelRef("level-3f", "3F"), stage = "approach")
        val upRes = resolveTransitionMetadata(trUp, station, namedIdx)
        assertEquals("right", upRes.exitDoorSide)
        assertEquals(270f, upRes.boardDoorDeg)
        assertEquals(0f, upRes.exitDoorDeg)
        // Going DOWN 3F (0 deg) -> 1F (270 deg) => +270 deg => "left"
        val trDown = trUp.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F"))
        val downRes = resolveTransitionMetadata(trDown, station, namedIdx)
        assertEquals("left", downRes.exitDoorSide)
        // Explicit door.exit still overrides graph-synthesized bearings.
        assertEquals("front", resolveTransitionMetadata(trUp.copy(door = DoorHint("front", "front")), station, namedIdx).exitDoorSide)

        // 2. Anonymous multi-segment elevator shaft (no asset_id/connector_id/unit_id/key) -> derived "edge:<root>" AND null assetId byLevelPair!
        val anonGraph = """{
            "edges":[
                {"id":42,"from":20,"to":21,"connector":"elevator","start_bearing_deg":270,"end_bearing_deg":270,"step_free":true},
                {"id":43,"from":21,"to":22,"connector":"elevator","start_bearing_deg":270,"end_bearing_deg":90,"step_free":true}
            ],
            "nodes":[
                {"id":20,"level_id":"level-1f","kind":"elevator"},
                {"id":21,"level_id":"level-2f","kind":"elevator"},
                {"id":22,"level_id":"level-3f","kind":"elevator"}
            ]
        }"""
        val anonPkg = writeZipEntries(
            "graph-anon.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{},$manifestLevels}""",
                "network/graph.json" to anonGraph,
            ),
        )
        val anonIdx = ConnectorViewsIndex.loadFromPackage(anonPkg, station)
        val trAnonNull = TransitionState(assetId = null, kind = "elevator", direction = "up", from = LevelRef("level-1f", "1F"), to = LevelRef("level-3f", "3F"), stage = "approach")
        val anonNullRes = resolveTransitionMetadata(trAnonNull, station, anonIdx)
        assertEquals("rear", anonNullRes.exitDoorSide)
        assertEquals(listOf("1F" to true, "2F" to true, "3F" to true), anonNullRes.stops.map { it.shortName to it.isStop })
        // Derived edge:<id> key resolves directly as well.
        assertEquals("rear", resolveTransitionMetadata(trAnonNull.copy(assetId = "edge:42"), station, anonIdx).exitDoorSide)
        assertEquals("rear", resolveTransitionMetadata(trAnonNull.copy(assetId = "edge:43"), station, anonIdx).exitDoorSide)
        // Explicit unrelated named asset does NOT borrow anonymous shaft's bearings.
        assertNull(resolveTransitionMetadata(trAnonNull.copy(assetId = "ev-other"), station, anonIdx).exitDoorSide)

        // 3. Ambiguous byLevelPair with conflicting bearings when assetId == null suppresses ambiguous door hint.
        val ambiguousJson = """{"schema_version":1,"coordinate_frame":"local_z_up_m","views":[""" +
            """{"asset_id":"ev-east","kind":"elevator","stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":90}]},""" +
            """{"asset_id":"ev-west","kind":"elevator","stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":0}]}""" +
            """]}"""
        val ambiguousIdx = ConnectorViewsIndex.parseJson(ambiguousJson)
        assertNull("Conflicting anonymous level-pair bearings must not emit an ambiguous door hint", resolveTransitionMetadata(trAnonNull, station, ambiguousIdx).exitDoorSide)
        assertEquals("rear", resolveTransitionMetadata(trAnonNull.copy(assetId = "ev-east"), station, ambiguousIdx).exitDoorSide)
        assertEquals("right", resolveTransitionMetadata(trAnonNull.copy(assetId = "ev-west"), station, ambiguousIdx).exitDoorSide)
    }

    @Test
    fun multi_building_same_short_name_prefers_departure_building_without_connector_views() {
        val multiBldgStation = PackageInfo(
            stationId = "multi-bldg",
            schemaVersion = "1.4",
            generation = 1,
            levels = listOf(
                Level(levelId = "bldg-a-1f", shortName = "1F", buildingId = "bldg-a", ordinal = 0, zM = 0.0, floor = 0),
                Level(levelId = "bldg-b-2f", shortName = "2F", buildingId = "bldg-b", ordinal = 1, zM = 6.0, floor = 1),
                Level(levelId = "bldg-a-2f", shortName = "2F", buildingId = "bldg-a", ordinal = 1, zM = 6.0, floor = 2),
                Level(levelId = "bldg-a-3f", shortName = "3F", buildingId = "bldg-a", ordinal = 2, zM = 11.0, floor = 3),
            ),
            floors = listOf(
                FloorGroup(shortName = "1F", zM = 0.0, canonicalLevelId = "bldg-a-1f", levelIds = listOf("bldg-a-1f")),
                FloorGroup(shortName = "2F", zM = 6.0, canonicalLevelId = "bldg-b-2f", levelIds = listOf("bldg-b-2f")),
                FloorGroup(shortName = "2F", zM = 6.0, canonicalLevelId = "bldg-a-2f", levelIds = listOf("bldg-a-2f")),
                FloorGroup(shortName = "3F", zM = 11.0, canonicalLevelId = "bldg-a-3f", levelIds = listOf("bldg-a-3f")),
            ),
        )
        val tr = TransitionState(
            assetId = "ev-a",
            kind = "elevator",
            direction = "up",
            from = LevelRef("bldg-a-1f", "1F"),
            to = LevelRef("bldg-a-3f", "3F"),
            stage = "approach",
            stops = listOf("1F", "2F", "3F"),
        )
        val res = resolveTransitionMetadata(tr, multiBldgStation, ConnectorViewsIndex.EMPTY)
        assertEquals("bldg-a-2f", res.stops[1].levelId)
        assertEquals("2F", res.stops[1].shortName)
    }

    @Test
    fun p2_r1_anonymous_bearingless_express_elevator_never_borrows_sibling_door_or_stops() {
        val station = sampleStation()
        val manifestFloors = """"floors":[""" +
            """{"level_id":"level-b1f","short_name":"B1F","ordinal":-1,"z_m":-6.0},""" +
            """{"level_id":"level-1f","short_name":"1F","ordinal":0,"z_m":0.0},""" +
            """{"level_id":"level-2f","short_name":"2F","ordinal":1,"z_m":6.0},""" +
            """{"level_id":"level-3f","short_name":"3F","ordinal":2,"z_m":11.0}]"""
        val graph = """{
            "nodes":[
                {"id":10,"level_id":"level-1f","kind":"elevator"},
                {"id":20,"level_id":"level-2f","kind":"elevator"},
                {"id":30,"level_id":"level-3f","kind":"elevator"},
                {"id":9101,"level_id":"level-1f","kind":"elevator"},
                {"id":9301,"level_id":"level-3f","kind":"elevator"}
            ],
            "edges":[
                {"id":101,"from":10,"to":20,"connector":"elevator","asset_id":"ev-a","start_bearing_deg":270.0,"end_bearing_deg":270.0},
                {"id":102,"from":20,"to":30,"connector":"elevator","asset_id":"ev-a","start_bearing_deg":270.0,"end_bearing_deg":90.0},
                {"id":9001,"from":9101,"to":9301,"connector":"elevator"}
            ]
        }"""
        val pkg = writeZipEntries(
            "p2-r1-anon-bearingless-sibling.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"network_graph":"network/graph.json"},$manifestFloors}""",
                "network/graph.json" to graph,
            ),
        )
        val idx = ConnectorViewsIndex.loadFromPackage(pkg, station)
        assertNotNull("Bearing-less anonymous elevator must remain indexed by canonical asset id", idx.byAssetId["edge:9001"])

        val anonUp = TransitionState(
            assetId = "edge:9001",
            kind = "elevator",
            direction = "up",
            from = LevelRef("level-1f", "1F"),
            to = LevelRef("level-3f", "3F"),
            stage = "approach",
            stops = listOf("1F", "3F"),
        )
        val anonDown = anonUp.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F"))
        for (tr in listOf(anonUp, anonDown)) {
            val res = resolveTransitionMetadata(tr, station, idx)
            assertNull("Anonymous bearing-less elevator must not borrow sibling ev-a door side", res.exitDoorSide)
            assertNull(res.boardDoorDeg)
            assertNull(res.exitDoorDeg)
            assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), res.stops.map { it.shortName to it.isStop })
        }
        // Explicit door.exit still takes precedence on bearing-less anonymous express elevator.
        val withExplicit = resolveTransitionMetadata(anonUp.copy(door = DoorHint("front", "left")), station, idx)
        assertEquals("left", withExplicit.exitDoorSide)
        assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), withExplicit.stops.map { it.shortName to it.isStop })

        // Sibling ev-a still resolves its own bearings and 2F stop in both directions.
        val sibUp = anonUp.copy(assetId = "ev-a", stops = listOf("1F", "2F", "3F"))
        val sibDown = sibUp.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F"))
        for (tr in listOf(sibUp, sibDown)) {
            val res = resolveTransitionMetadata(tr, station, idx)
            assertEquals("rear", res.exitDoorSide)
            assertEquals(listOf("1F" to true, "2F" to true, "3F" to true), res.stops.map { it.shortName to it.isStop })
        }
    }

    @Test
    fun p2_r2_manifest_network_graph_custom_path_omitted_and_null_default() {
        val station = sampleStation()
        val manifestLevels = """"levels":[{"level_id":"level-1f","short_name":"1F","ordinal":0,"z_m":0.0},{"level_id":"level-3f","short_name":"3F","ordinal":2,"z_m":11.0}]"""
        val graph = """{
            "nodes":[{"id":1,"level_id":"level-1f","kind":"elevator"},{"id":2,"level_id":"level-3f","kind":"elevator"}],
            "edges":[{"id":55,"from":1,"to":2,"connector":"elevator","asset_id":"ev-a","start_bearing_deg":270.0,"end_bearing_deg":90.0}]
        }"""
        val trUp = TransitionState(assetId = "ev-a", kind = "elevator", direction = "up", from = LevelRef("level-1f", "1F"), to = LevelRef("level-3f", "3F"), stage = "approach")
        val trDown = trUp.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F"))

        val customPkg = writeZipEntries(
            "p2-r2-custom-network-graph.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"network_graph":"routing/custom_graph.json"},$manifestLevels}""",
                "routing/custom_graph.json" to graph,
            ),
        )
        val customIdx = ConnectorViewsIndex.loadFromPackage(customPkg, station)
        assertEquals("rear", resolveTransitionMetadata(trUp, station, customIdx).exitDoorSide)
        assertEquals("rear", resolveTransitionMetadata(trDown, station, customIdx).exitDoorSide)

        val omittedPkg = writeZipEntries(
            "p2-r2-omitted-network-graph.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{},$manifestLevels}""",
                "network/graph.json" to graph,
            ),
        )
        assertEquals("rear", resolveTransitionMetadata(trUp, station, ConnectorViewsIndex.loadFromPackage(omittedPkg, station)).exitDoorSide)

        val nullPkg = writeZipEntries(
            "p2-r2-null-network-graph.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"network_graph":null},$manifestLevels}""",
                "network/graph.json" to graph,
            ),
        )
        assertEquals("rear", resolveTransitionMetadata(trDown, station, ConnectorViewsIndex.loadFromPackage(nullPkg, station)).exitDoorSide)
    }

    @Test
    fun p2_r3_authored_edge_keys_resolution_precedence_first_wins_and_kind_filter() {
        val station = sampleStation()
        val json = """{"schema_version":1,"coordinate_frame":"local_z_up_m","views":[""" +
            """{"asset_id":"elevator:b1:ev-1","kind":"elevator","edge_keys":["ek-ev-1","ek-dup"],""" +
            """"stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":0}]},""" +
            """{"asset_id":"elevator:b1:ev-2","kind":"elevator","edge_keys":["ek-dup","shared-id"],""" +
            """"stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":270}]},""" +
            """{"asset_id":"shared-id","kind":"elevator","edge_keys":[],""" +
            """"stops":[{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":90}]},""" +
            """{"asset_id":"esc:1","kind":"escalator","edge_keys":["ek-esc-only"],""" +
            """"lower":{"level_id":"level-1f","ordinal":0,"z_m":0.0},"upper":{"level_id":"level-3f","ordinal":2,"z_m":11.0},"stops":[]}""" +
            """]}"""
        val idx = ConnectorViewsIndex.parseJson(json)

        // Direct edge_key resolution in BOTH directions (express skipping 2F, 270->0 = right, 0->270 = left).
        val up = TransitionState(assetId = "ek-ev-1", kind = "elevator", direction = "up", from = LevelRef("level-1f", "1F"), to = LevelRef("level-3f", "3F"), stage = "approach")
        val upRes = resolveTransitionMetadata(up, station, idx)
        assertEquals("right", upRes.exitDoorSide)
        assertEquals(270f, upRes.boardDoorDeg)
        assertEquals(0f, upRes.exitDoorDeg)
        assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), upRes.stops.map { it.shortName to it.isStop })

        val down = up.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F"))
        val downRes = resolveTransitionMetadata(down, station, idx)
        assertEquals("left", downRes.exitDoorSide)
        assertEquals(0f, downRes.boardDoorDeg)
        assertEquals(270f, downRes.exitDoorDeg)
        assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), downRes.stops.map { it.shortName to it.isStop })

        // First-wins on duplicate edge_key ("ek-dup" -> ev-1 "right", NOT ev-2 "front").
        assertEquals("right", resolveTransitionMetadata(up.copy(assetId = "ek-dup"), station, idx).exitDoorSide)

        // Precedence: byAssetId ("shared-id" -> "rear") beats byEdgeKey ("shared-id" on ev-2 -> "front").
        assertEquals("rear", resolveTransitionMetadata(up.copy(assetId = "shared-id"), station, idx).exitDoorSide)

        // Kind filter on byEdgeKey: escalator edge_key must not match an elevator transition.
        assertNull(resolveTransitionMetadata(up.copy(assetId = "ek-esc-only"), station, idx).exitDoorSide)
    }

    @Test
    fun transition_edge_keys_join_authored_view_when_graph_asset_id_differs() {
        val station = sampleStation()
        // A parallel local elevator comes first and stops at 2F with front doors; the express
        // view is authored under its own asset_id and joins the graph only through edge_keys.
        val json = """{"schema_version":1,"coordinate_frame":"local_z_up_m","views":[""" +
            """{"asset_id":"ev-a","kind":"elevator","edge_keys":["ek-local"],"stops":[""" +
            """{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":0},""" +
            """{"level_id":"level-2f","ordinal":1,"z_m":6.0,"door_bearing_deg":0},""" +
            """{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":0}]},""" +
            """{"asset_id":"elevator:authored:express","kind":"elevator","edge_keys":["ek-express-1","ek-express-2"],"stops":[""" +
            """{"level_id":"level-1f","ordinal":0,"z_m":0.0,"door_bearing_deg":270},""" +
            """{"level_id":"level-3f","ordinal":2,"z_m":11.0,"door_bearing_deg":90}]},""" +
            """{"asset_id":"esc:1","kind":"escalator","edge_keys":["ek-esc"],""" +
            """"lower":{"level_id":"level-1f","ordinal":0,"z_m":0.0},"upper":{"level_id":"level-3f","ordinal":2,"z_m":11.0},"stops":[]}""" +
            """]}"""
        val idx = ConnectorViewsIndex.parseJson(json)
        val wire = """{"transition_index":0,"asset_id":"ev-graph-express","edge_keys":["ek-express-1","ek-express-2"],""" +
            """"kind":"elevator","direction":"up","from":{"level_id":"level-1f","short_name":"1F"},""" +
            """"to":{"level_id":"level-3f","short_name":"3F"},"stage":"riding","stops":["1F","2F","3F"]}"""
        val up = wireJson.decodeFromString(TransitionState.serializer(), wire)
        assertEquals(listOf("ek-express-1", "ek-express-2"), up.edgeKeys)

        val upRes = resolveTransitionMetadata(up, station, idx)
        assertEquals(270f, upRes.boardDoorDeg)
        assertEquals(90f, upRes.exitDoorDeg)
        assertEquals("rear", upRes.exitDoorSide)
        assertEquals("Rear doors open", transitionDoorHintText(upRes, Lang.En))
        assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), upRes.stops.map { it.shortName to it.isStop })

        // Reverse ride, with a one-sided graph door hint that names only the entry.
        val down = up.copy(
            direction = "down",
            from = LevelRef("level-3f", "3F"),
            to = LevelRef("level-1f", "1F"),
            door = DoorHint(entry = "front", exit = null),
            stops = listOf("3F", "2F", "1F"),
        )
        val downRes = resolveTransitionMetadata(down, station, idx)
        assertEquals("rear", downRes.exitDoorSide)
        assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), downRes.stops.map { it.shortName to it.isStop })

        // A view matched by asset_id still wins over edge_keys.
        assertEquals("front", resolveTransitionMetadata(up.copy(assetId = "ev-a"), station, idx).exitDoorSide)
        // Edge keys of another connector kind never match, and no keys never borrow a sibling.
        assertNull(resolveTransitionMetadata(up.copy(edgeKeys = listOf("ek-esc")), station, idx).exitDoorSide)
        assertNull(resolveTransitionMetadata(up.copy(edgeKeys = emptyList()), station, idx).exitDoorSide)
    }

    @Test
    fun authored_plus_graph_mixed_source_and_ambiguous_stops_never_hallucinate() {
        val station = sampleStation()
        val cv = bearingConnectorViewsJson(include2fStop = true, exitBearingDeg = 90f)
        val pkg = writeZipEntries(
            "authored-mixed-sibling.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"connector_views":"3d/connector_views.json","network_graph":"network/graph.json"}}""",
                "3d/connector_views.json" to cv,
                "network/graph.json" to """{"nodes":[],"edges":[]}""",
            ),
        )
        val idx = ConnectorViewsIndex.loadFromPackage(pkg, station)

        // Riding authored ev-a resolves rear + 2F=true in both directions.
        val evAUp = TransitionState(assetId = "ev-a", kind = "elevator", direction = "up", from = LevelRef("level-1f", "1F"), to = LevelRef("level-3f", "3F"), stage = "approach", stops = listOf("1F", "2F", "3F"))
        assertEquals("rear", resolveTransitionMetadata(evAUp, station, idx).exitDoorSide)
        assertEquals("rear", resolveTransitionMetadata(evAUp.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F")), station, idx).exitDoorSide)

        // Riding unauthored sibling ev-b or anonymous edge:9001 must NOT borrow ev-a's door side or 2F stop!
        for (otherId in listOf("ev-b", "edge:9001")) {
            val otherUp = TransitionState(assetId = otherId, kind = "elevator", direction = "up", from = LevelRef("level-1f", "1F"), to = LevelRef("level-3f", "3F"), stage = "approach", stops = listOf("1F", "3F"))
            val otherDown = otherUp.copy(direction = "down", from = LevelRef("level-3f", "3F"), to = LevelRef("level-1f", "1F"))
            for (tr in listOf(otherUp, otherDown)) {
                val res = resolveTransitionMetadata(tr, station, idx)
                assertNull("$otherId must not borrow ev-a door side", res.exitDoorSide)
                assertEquals(listOf("1F" to true, "2F" to false, "3F" to true), res.stops.map { it.shortName to it.isStop })
            }
        }
    }

    @Test
    fun p3_unionfind_canonical_root_schema_version_int_floor_ordinals_and_optional_failures() {
        val station = sampleStation()
        val manifestFloors = """"floors":[""" +
            """{"level_id":"level-b1f","short_name":"B1F","ordinal":-1,"z_m":-6.0},""" +
            """{"level_id":"level-1f","short_name":"1F","ordinal":0,"z_m":0.0},""" +
            """{"level_id":"level-2f","short_name":"2F","ordinal":1,"z_m":6.0},""" +
            """{"level_id":"level-3f","short_name":"3F","ordinal":2,"z_m":11.0}]"""

        // 1. Out-of-order UnionFind (7001, 7002, bridging 7003) -> canonical root must be smaller index edge:7001
        //    AND standalone loadFromPackage(file, station = null) must preserve manifest.floors[].ordinal!
        val ufGraph = """{
            "nodes":[
                {"id":422,"level_id":"level-b1f","kind":"elevator"},
                {"id":124,"level_id":"level-1f","kind":"elevator"},
                {"id":224,"level_id":"level-2f","kind":"elevator"},
                {"id":322,"level_id":"level-3f","kind":"elevator"}
            ],
            "edges":[
                {"id":7001,"from":422,"to":124,"connector":"elevator","start_bearing_deg":270.0,"end_bearing_deg":270.0},
                {"id":7002,"from":224,"to":322,"connector":"elevator","start_bearing_deg":180.0,"end_bearing_deg":90.0},
                {"id":7003,"from":124,"to":224,"connector":"elevator"}
            ]
        }"""
        val ufPkg = writeZipEntries(
            "p3-unionfind-ordinals.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"network_graph":"network/graph.json"},$manifestFloors}""",
                "network/graph.json" to ufGraph,
            ),
        )
        val ufIdx = ConnectorViewsIndex.loadFromPackage(ufPkg, station = null)
        assertEquals(listOf("edge:7001"), ufIdx.views.map { it.assetId })
        assertEquals(listOf(-1, 0, 1, 2), ufIdx.views.single().stops.map { it.ordinal })

        // 2. String schema_version ("1") or float (1.5) rejected cleanly without throwing.
        val stringSchema = """{"schema_version":"1","coordinate_frame":"local_z_up_m","views":[{"asset_id":"ev-a","kind":"elevator","stops":[]}]}"""
        val floatSchema = """{"schema_version":1.5,"coordinate_frame":"local_z_up_m","views":[{"asset_id":"ev-a","kind":"elevator","stops":[]}]}"""
        assertTrue(ConnectorViewsIndex.parseJson(stringSchema).views.isEmpty())
        assertTrue(ConnectorViewsIndex.parseJson(floatSchema).views.isEmpty())

        // 3. Optional data failures (corrupt JSON / truncated graph) return EMPTY without crashing station load.
        val corruptCv = writeZipEntries(
            "corrupt-cv.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"connector_views":"3d/connector_views.json"}}""",
                "3d/connector_views.json" to "{not valid json!!!",
            ),
        )
        assertTrue(ConnectorViewsIndex.loadFromPackage(corruptCv, station).views.isEmpty())

        val corruptGraph = writeZipEntries(
            "corrupt-graph.knznav",
            mapOf(
                "manifest.json" to """{"schema_version":"1.4","anchor":{"elev_m":0.0},"entries":{"network_graph":"network/graph.json"}}""",
                "network/graph.json" to """{"nodes":[{"id":1,"level_id":"level-1f"}],"edges":[{"id":""",
            ),
        )
        assertTrue(ConnectorViewsIndex.loadFromPackage(corruptGraph, station).views.isEmpty())
    }
}
