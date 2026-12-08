package dev.kanizu.nav

import android.hardware.SensorManager
import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.FrameBuffer
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.KnzMap
import dev.kanizu.nav.core.KnzPackage
import dev.kanizu.nav.core.KnzSession
import dev.kanizu.nav.core.MapFrame
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.PositionResult
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.SearchResult
import dev.kanizu.nav.core.Viewport
import dev.kanizu.nav.sensors.LiveSensorCollector
import kotlinx.serialization.json.double
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.UUID
import kotlin.math.abs
import kotlin.math.hypot

/**
 * Underground weak-signal resilience suite exercising the real JNI `KnzSession` and `KnzMap`
 * on-device under realistic subterranean failure modes:
 *
 * 1. Degraded multipath GPS (`45–150 m` jumping 30–80 m off-corridor) + `> 20 s` underground
 *    blackout -> zero erratic wall-jumping or reroute thrashing, smooth PDR continuity, and
 *    clean transition to `stale == true` (`KNZ_POSITION_STALE`).
 * 2. Severe magnetic interference (`120–200 µT` spikes + `SENSOR_STATUS_UNRELIABLE`) ->
 *    `MAG-VETO` holds heading stable without wild spin, indoor gyro mode (`yaw_rel_deg` present)
 *    stays immune to magnetometer pull even after clean `~45 µT` return, and magnetometer-only
 *    fallback mode (`yaw_rel_deg` omitted) latches during spikes and recovers after 3+ clean
 *    `~45 µT` readings.
 * 3. 100% offline / zero-network survival across station open, 2D/3D render, search, routing,
 *    active nav, and anchor resolution.
 * 4. Clean re-acquisition from `stale == true` blackout via (a) QR/NFC anchor snap and
 *    (b) crisp `< 8 m` outdoor street-exit GPS fix.
 */
@RunWith(AndroidJUnit4::class)
class WeakSignalResilienceTest {
    private val context get() = HardwareTestSupport.targetContext()

    private fun angularDiffDeg(a: Double, b: Double): Double {
        var d = (a - b) % 360.0
        if (d > 180.0) d -= 360.0
        if (d < -180.0) d += 360.0
        return abs(d)
    }

    private fun renderFrame(map: KnzMap, dtS: Float = 1f / 60f): MapFrame {
        val buf = FrameBuffer(64)
        map.renderFrame(dtS, buf)
        return MapFrame.read(buf.buffer)
    }

    @Test
    fun degraded_multipath_gps_and_underground_blackout_transition_to_stale_without_wall_jumping() {
        val fixture = HardwareTestSupport.copyBundledFixture(
            context = context,
            outName = "hw1-weak-multipath-${UUID.randomUUID()}.knznav",
        )
        try {
            KnzPackage.open(fixture).use { pkg ->
                val infoJson = KnzJson.parseToJsonElement(pkg.describe("info")).jsonObject
                val anchor = infoJson["anchor"]!!.jsonObject
                val anchorLon = anchor["lon"]!!.jsonPrimitive.double
                val anchorLat = anchor["lat"]!!.jsonPrimitive.double

                KnzSession(pkg).use { session ->
                    KnzMap(pkg, session).use { map ->
                        map.setViewport(Viewport(720, 1280, 2f))
                        map.call("map.fly_to", """{"east":0,"north":0,"span_m":120}""")

                        // Plan a multi-floor route and start live navigation.
                        val plan = KnzJson.decodeFromString<RoutePlan>(
                            session.call(
                                "route.plan",
                                """{"from":{"poi_id":"poi-entrance-sw"},"to":{"poi_id":"poi-platform-3"},"profile":"fastest","now_unix_ms":1800000000000}""",
                            ),
                        )
                        assertTrue("route plan must succeed", plan.isRoute)

                        // Pin at entrance, then advance 3 clean PDR steps so tier == "sensor".
                        var tMs = 1_800_000_000_000L
                        val pinned = KnzJson.decodeFromString<PositionResult>(
                            session.call("position.pin", """{"at":{"poi_id":"poi-entrance-sw"},"timestamp_ms":$tMs}"""),
                        )
                        val pinnedEst = requireNotNull(pinned.estimate)

                        session.call(
                            "nav.start",
                            """{"mode":"live","locale":"en","voice":"mute","profile":"fastest","now_ms":$tMs}""",
                        )

                        var lastX = pinnedEst.xyz[0]
                        var lastY = pinnedEst.xyz[1]
                        for (k in 1..3) {
                            tMs += 700L
                            val res = KnzJson.decodeFromString<PositionResult>(
                                session.call(
                                    "position.sensors",
                                    """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":0.0,"heading_accuracy_deg":15.0,"yaw_rel_deg":0.0,"mag_field_ut":45.0}]}""",
                                ),
                            )
                            val est = requireNotNull(res.estimate)
                            val jump = hypot(est.xyz[0] - lastX, est.xyz[1] - lastY)
                            assertTrue("baseline PDR step $k jump ($jump m) must stay smooth", jump < 3.5)
                            lastX = est.xyz[0]
                            lastY = est.xyz[1]
                        }

                        // Inject noisy multipath GPS fixes (45–150 m accuracy, 30–80 m off-corridor jumps).
                        val multipathCases = listOf(
                            Triple(45.0, 35.0, 45.0),
                            Triple(-60.0, 55.0, 75.0),
                            Triple(80.0, -40.0, 110.0),
                            Triple(-75.0, -65.0, 150.0),
                        )
                        for ((dx, dy, accM) in multipathCases) {
                            tMs += 1_000L
                            val (badLon, badLat) = HardwareTestSupport.enuToLonLat(anchorLon, anchorLat, lastX + dx, lastY + dy)
                            val raw = session.call(
                                "position.sensors",
                                """{"radio":[{"timestamp_ms":$tMs,"lon":$badLon,"lat":$badLat,"accuracy_m":$accM,"source":"gnss_outdoor"}]}""",
                            )
                            val obj = KnzJson.parseToJsonElement(raw).jsonObject
                            val estObj = obj["estimate"]?.jsonObject
                            assertNotNull(estObj)
                            val verdict = estObj!!["radio"]?.jsonObject?.get("verdict")?.jsonPrimitive?.content
                            assertEquals("degraded ${accM}m multipath GPS must be gated out as outlier", "outlier", verdict)
                            val xyz = estObj["xyz"]!!.jsonArray
                            val newX = xyz[0].jsonPrimitive.double
                            val newY = xyz[1].jsonPrimitive.double
                            val jump = hypot(newX - lastX, newY - lastY)
                            assertTrue("multipath GPS (${accM}m) must cause ZERO wall-jumping (jumped $jump m)", jump < 2.0)
                            val navKind = obj["nav"]?.jsonObject?.get("phase")?.jsonObject?.get("kind")?.jsonPrimitive?.content
                            assertFalse("multipath GPS must not cause off-route reroute thrashing", navKind == "off_route")
                        }

                        // > 20 s underground GPS silence with steady PDR steps: smooth PDR continuity, zero thrashing.
                        var rerouteOffers = 0
                        for (s in 1..30) {
                            tMs += 750L // 22.5 s of GPS-free underground walking
                            val res = KnzJson.decodeFromString<PositionResult>(
                                session.call(
                                    "position.sensors",
                                    """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":0.0,"heading_accuracy_deg":15.0,"yaw_rel_deg":0.0,"mag_field_ut":45.0}]}""",
                                ),
                            )
                            val est = requireNotNull(res.estimate)
                            val stepDist = hypot(est.xyz[0] - lastX, est.xyz[1] - lastY)
                            assertTrue("GPS-free PDR step $s must remain continuous (jump=$stepDist m)", stepDist < 3.5)
                            if (res.nav?.prompt?.kind == "reroute_offer") rerouteOffers++
                            lastX = est.xyz[0]
                            lastY = est.xyz[1]
                        }
                        assertTrue("underground PDR walk must not thrash reroute offers ($rerouteOffers)", rerouteOffers <= 1)

                        // Verify fresh sensor frame is not stale yet, then simulate > 20 s total sensor blackout.
                        val freshFrame = renderFrame(map, 1f / 60f)
                        assertNotNull(freshFrame.position)
                        assertFalse("active sensor fix must start non-stale", freshFrame.position!!.stale)

                        tMs += 25_000L
                        session.call("nav.tick", """{"now_ms":$tMs}""")
                        var staleFrame = freshFrame
                        repeat(15) {
                            staleFrame = renderFrame(map, 1.0f)
                        }
                        assertNotNull("projected position must still exist during blackout", staleFrame.position)
                        assertTrue(
                            "position must transition cleanly to stale=true (KNZ_POSITION_STALE) after > 20 s blackout",
                            staleFrame.position!!.stale,
                        )
                    }
                }
            }
        } finally {
            fixture.delete()
        }
    }

    @Test
    fun severe_magnetic_interference_triggers_mag_veto_and_recovers_after_clean_earth_field() {
        // Verify Android collector helpers classify unreliable accuracy and magnetic spikes properly.
        val unreliableAcc = LiveSensorCollector.headingAccuracyDegForStatus(SensorManager.SENSOR_STATUS_UNRELIABLE)
        assertEquals(90.0, unreliableAcc, 1e-6)
        val spikeMag = LiveSensorCollector.magneticFieldMagnitudeUt(floatArrayOf(120f, 95f, 80f))
        assertNotNull(spikeMag)
        assertTrue("120-200 uT spike must compute > 150 uT (got $spikeMag)", spikeMag!! > 150.0)

        val fixture = HardwareTestSupport.copyBundledFixture(
            context = context,
            outName = "hw1-weak-magveto-${UUID.randomUUID()}.knznav",
        )
        try {
            KnzPackage.open(fixture).use { pkg ->
                KnzSession(pkg).use { session ->
                    var tMs = 1_800_000_000_000L
                    session.call("position.pin", """{"at":{"poi_id":"poi-entrance-sw"},"timestamp_ms":$tMs}""")

                    // Establish clean baseline heading near 90° with normal earth field (~45 uT).
                    var baselineHeading = 90.0
                    for (k in 0 until 4) {
                        tMs += 600L
                        val res = KnzJson.decodeFromString<PositionResult>(
                            session.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":90.0,"heading_accuracy_deg":15.0,"yaw_rel_deg":0.0,"mag_field_ut":45.0}]}""",
                            ),
                        )
                        baselineHeading = requireNotNull(res.estimate?.headingDeg) { "baseline heading must be present" }
                    }
                    assertTrue(
                        "baseline heading ($baselineHeading) should lock near 90 deg",
                        angularDiffDeg(baselineHeading, 90.0) < 25.0,
                    )

                    // Inject severe 120–200 uT magnetic spikes + SENSOR_STATUS_UNRELIABLE (90 deg sigma)
                    // pointing 170° away (260° garbage compass) while gyro yaw_rel_deg remains steady.
                    val spikesUt = listOf(125.0, 155.0, 195.0, 170.0, 130.0)
                    var prevHeading = baselineHeading
                    for ((i, magUt) in spikesUt.withIndex()) {
                        tMs += 600L
                        val yawRel = i * 1.0
                        val res = KnzJson.decodeFromString<PositionResult>(
                            session.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":260.0,"heading_accuracy_deg":$unreliableAcc,"yaw_rel_deg":$yawRel,"mag_field_ut":$magUt}]}""",
                            ),
                        )
                        val h = requireNotNull(res.estimate?.headingDeg)
                        val tickDelta = angularDiffDeg(h, prevHeading)
                        val driftFromBaseline = angularDiffDeg(h, baselineHeading)
                        assertTrue(
                            "MAG-VETO must prevent wild heading spin on ${magUt}uT spike (tickDelta=$tickDelta, h=$h)",
                            tickDelta < 45.0,
                        )
                        assertTrue(
                            "MAG-VETO must not snap > 90 deg toward garbage 260 deg mag (drift=$driftFromBaseline, h=$h)",
                            driftFromBaseline < 90.0,
                        )
                        prevHeading = h
                    }

                    // Part A (Indoor Gyro Mode — `yaw_rel_deg` present):
                    // Return to normal earth magnetic field (~45 uT) while holding gyro `yaw_rel_deg`
                    // FIXED at 4.0° indoors and introducing a +35° magnetometer discrepancy (`targetMag`).
                    // Per PR-P4b, periodic magnetometer fusion is disabled indoors in gyro mode to
                    // eliminate 1500 V DC traction deflections, so heading MUST stay locked rock-solid
                    // at `heldHeading` instead of getting dragged toward indoor `targetMag`.
                    val heldHeading = prevHeading
                    val targetMag = (heldHeading + 35.0) % 360.0
                    var recoveredHeading = heldHeading
                    for (k in 1..6) {
                        tMs += 2_000L
                        val res = KnzJson.decodeFromString<PositionResult>(
                            session.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":$targetMag,"heading_accuracy_deg":10.0,"yaw_rel_deg":4.0,"mag_field_ut":45.0}]}""",
                            ),
                        )
                        val h = requireNotNull(res.estimate?.headingDeg)
                        assertTrue("indoor gyro step $k must stay finite", h.isFinite())
                        assertTrue(
                            "indoor gyro mode must remain immune to indoor magnetometer pull on step $k (h=$h, held=$heldHeading, targetMag=$targetMag)",
                            angularDiffDeg(h, heldHeading) < 3.0,
                        )
                        recoveredHeading = h
                    }
                    assertTrue(
                        "indoor gyro mode must stay locked rock-solid at heldHeading after clean 45 uT return (held=$heldHeading, recovered=$recoveredHeading, targetMag=$targetMag)",
                        angularDiffDeg(recoveredHeading, heldHeading) < 3.0,
                    )
                }

                // Part B (Magnetometer-Only Fallback Mode — omit `yaw_rel_deg`):
                // On a clean session without gyro yaw, verify MAG-VETO latches during severe
                // 120–190 uT interference (holding heading steady instead of snapping to 260°),
                // stays vetoed for clean steps 1..2, and un-latches after 3+ clean 45 uT readings
                // so magnetometer genuinely pulls heading toward `targetMag`.
                KnzSession(pkg).use { magOnlySession ->
                    var tMs = 1_800_000_000_000L
                    magOnlySession.call("position.pin", """{"at":{"poi_id":"poi-entrance-sw"},"timestamp_ms":$tMs}""")

                    // Seed baseline heading at 45 uT (heading_deg = 90.0, no yaw_rel_deg).
                    var magBaselineHeading = 90.0
                    for (k in 0 until 3) {
                        tMs += 600L
                        val res = KnzJson.decodeFromString<PositionResult>(
                            magOnlySession.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":90.0,"heading_accuracy_deg":15.0,"mag_field_ut":45.0}]}""",
                            ),
                        )
                        magBaselineHeading = requireNotNull(res.estimate?.headingDeg) { "mag-only baseline heading must be present" }
                    }
                    assertTrue(
                        "mag-only baseline heading ($magBaselineHeading) should lock near 90 deg",
                        angularDiffDeg(magBaselineHeading, 90.0) < 25.0,
                    )

                    // Inject severe 120 / 160 / 190 uT spikes pointing 260° (no yaw_rel_deg):
                    // MAG-VETO must latch and hold heading steady without snapping toward 260°.
                    val magOnlySpikesUt = listOf(120.0, 160.0, 190.0)
                    var magOnlyPrevHeading = magBaselineHeading
                    for (magUt in magOnlySpikesUt) {
                        tMs += 600L
                        val res = KnzJson.decodeFromString<PositionResult>(
                            magOnlySession.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":260.0,"heading_accuracy_deg":$unreliableAcc,"mag_field_ut":$magUt}]}""",
                            ),
                        )
                        val h = requireNotNull(res.estimate?.headingDeg)
                        val tickDelta = angularDiffDeg(h, magOnlyPrevHeading)
                        val driftFromBaseline = angularDiffDeg(h, magBaselineHeading)
                        assertTrue(
                            "mag-only MAG-VETO must hold heading steady on ${magUt}uT spike (tickDelta=$tickDelta, h=$h)",
                            tickDelta < 3.0,
                        )
                        assertTrue(
                            "mag-only MAG-VETO must not snap toward garbage 260 deg mag (drift=$driftFromBaseline, h=$h)",
                            driftFromBaseline < 3.0,
                        )
                        magOnlyPrevHeading = h
                    }

                    // Send 6 clean 45 uT readings at targetMag = (held + 35.0) % 360.0:
                    // Steps 1..2 stay vetoed (< 3 deg change); after 3+ clean readings MAG-VETO
                    // un-latches and heading genuinely pulls toward targetMag.
                    val magOnlyHeld = magOnlyPrevHeading
                    val magOnlyTarget = (magOnlyHeld + 35.0) % 360.0
                    val initialGap = angularDiffDeg(magOnlyHeld, magOnlyTarget)
                    var magOnlyRecovered = magOnlyHeld
                    for (k in 1..6) {
                        tMs += 2_000L
                        val res = KnzJson.decodeFromString<PositionResult>(
                            magOnlySession.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":$magOnlyTarget,"heading_accuracy_deg":10.0,"mag_field_ut":45.0}]}""",
                            ),
                        )
                        val h = requireNotNull(res.estimate?.headingDeg)
                        assertTrue("mag-only recovery step $k must stay finite", h.isFinite())
                        if (k <= 2) {
                            assertTrue(
                                "mag-only step $k (< 3 clean samples) must stay vetoed without jumping toward targetMag (h=$h, held=$magOnlyHeld)",
                                angularDiffDeg(h, magOnlyHeld) < 3.0,
                            )
                        }
                        magOnlyRecovered = h
                    }
                    val finalGap = angularDiffDeg(magOnlyRecovered, magOnlyTarget)
                    assertTrue(
                        "after 3+ clean 45 uT readings in mag-only mode, MAG-VETO must un-latch and pull heading toward $magOnlyTarget (held=$magOnlyHeld, recovered=$magOnlyRecovered, initialGap=$initialGap, finalGap=$finalGap)",
                        finalGap < initialGap - 3.0,
                    )
                }
            }
        } finally {
            fixture.delete()
        }
    }

    @Test
    fun offline_zero_network_survival_end_to_end() {
        val fixture = HardwareTestSupport.copyBundledFixture(
            context = context,
            outName = "hw1-weak-offline-${UUID.randomUUID()}.knznav",
        )
        try {
            KnzPackage.open(fixture).use { pkg ->
                val info = KnzJson.decodeFromString<PackageInfo>(pkg.describe("info"))
                val pois = KnzJson.decodeFromString<List<Poi>>(pkg.describe("pois"))
                assertTrue(info.floors.isNotEmpty())
                assertTrue(pois.size >= 2)

                KnzSession(pkg).use { session ->
                    // Search offline
                    val search = KnzJson.decodeFromString<SearchResult>(
                        session.call("search.query", """{"text":"Cafe","lang":"en","limit":10}"""),
                    )
                    assertTrue("offline POI search must return results", search.hits.isNotEmpty())

                    // Plan all profiles offline
                    for (profile in listOf("fastest", "step_free", "shortest")) {
                        val plan = KnzJson.decodeFromString<RoutePlan>(
                            session.call(
                                "route.plan",
                                """{"from":{"poi_id":"poi-entrance-sw"},"to":{"poi_id":"poi-platform-3"},"profile":"$profile","now_unix_ms":1800000000000}""",
                            ),
                        )
                        assertTrue("offline route.plan ($profile) must succeed", plan.isRoute)
                    }

                    // Active navigation + scrub offline
                    session.call("nav.start", """{"mode":"live","locale":"en","voice":"mute","profile":"fastest","now_ms":1800000000000}""")
                    val scrubbed = KnzJson.decodeFromString<PositionResult>(
                        session.call("position.scrub", """{"progress_m":25.0,"timestamp_ms":1800000001000}"""),
                    )
                    assertNotNull(scrubbed.estimate)
                    assertNotNull(scrubbed.nav)

                    // Anchor resolution offline
                    val anchored = KnzJson.decodeFromString<PositionResult>(
                        session.call("position.scan_anchor", """{"payload":"node:100","timestamp_ms":1800000002000}"""),
                    )
                    assertEquals("anchor", anchored.estimate?.tier)
                    assertTrue(anchored.estimate?.floorLocked == true)

                    // 2D & 3D headless render offline
                    KnzMap(pkg, session).use { map ->
                        map.setViewport(Viewport(720, 1280, 2f))
                        map.call("map.set_mode", """{"mode":"plan_2d"}""")
                        val f2d = renderFrame(map)
                        assertEquals(MapFrame.VIEW_PLAN_2D, f2d.viewMode)
                        map.call("map.set_mode", """{"mode":"oblique_3d"}""")
                        val f3d = renderFrame(map)
                        assertEquals(MapFrame.VIEW_OBLIQUE_3D, f3d.viewMode)
                    }
                }
            }
        } finally {
            fixture.delete()
        }
    }

    @Test
    fun clean_reacquisition_from_stale_blackout_via_anchor_and_outdoor_gps() {
        val tempDir = File(context.cacheDir, "hw1-reacq-${UUID.randomUUID()}")
        try {
            val outdoorPkgFile = HardwareTestSupport.buildOutdoorExitVariantOfBundledFixture(context, tempDir)
            KnzPackage.open(outdoorPkgFile).use { pkg ->
                val infoJson = KnzJson.parseToJsonElement(pkg.describe("info")).jsonObject
                val anchor = infoJson["anchor"]!!.jsonObject
                val anchorLon = anchor["lon"]!!.jsonPrimitive.double
                val anchorLat = anchor["lat"]!!.jsonPrimitive.double

                KnzSession(pkg).use { session ->
                    KnzMap(pkg, session).use { map ->
                        map.setViewport(Viewport(720, 1280, 2f))
                        map.call("map.fly_to", """{"east":0,"north":0,"span_m":140}""")

                        // (a) Enter underground stale blackout state on B1F (node 401) -> recover
                        // immediately via QR/NFC anchor snap.
                        var tMs = 1_800_000_000_000L
                        session.call("position.pin", """{"at":{"node_id":401},"timestamp_ms":$tMs}""")
                        tMs += 700L
                        session.call(
                            "position.sensors",
                            """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":90.0,"heading_accuracy_deg":15.0,"yaw_rel_deg":0.0,"mag_field_ut":45.0}]}""",
                        )
                        var blackoutFrame = renderFrame(map, 1f / 60f)
                        repeat(14) { blackoutFrame = renderFrame(map, 1.0f) }
                        assertTrue("underground silence must enter stale=true before anchor snap", blackoutFrame.position!!.stale)

                        tMs += 22_000L
                        val anchorRes = KnzJson.decodeFromString<PositionResult>(
                            session.call("position.scan_anchor", """{"payload":"node:402","timestamp_ms":$tMs}"""),
                        )
                        assertEquals("anchor", anchorRes.estimate?.tier)
                        assertTrue(anchorRes.estimate?.floorLocked == true)
                        assertTrue("anchor accuracy must be tight (<= 3.0 m)", (anchorRes.estimate?.accuracyM ?: 99.0) <= 3.0)
                        val afterAnchor = renderFrame(map, 1f / 60f)
                        assertNotNull(afterAnchor.position)
                        assertFalse("QR/NFC anchor snap must immediately clear stale=false", afterAnchor.position!!.stale)

                        // (b) Move to the outdoor street-exit corridor (edge 100 <-> 101, indoor=false),
                        // enter stale blackout, then recover immediately via crisp < 8 m outdoor GPS fix!
                        tMs += 1_000L
                        session.call("position.pin", """{"at":{"node_id":100},"timestamp_ms":$tMs}""")
                        for (k in 1..3) {
                            tMs += 700L
                            session.call(
                                "position.sensors",
                                """{"steps":[{"timestamp_ms":$tMs,"step_length_m":0.7,"heading_deg":0.0,"heading_accuracy_deg":15.0,"yaw_rel_deg":0.0,"mag_field_ut":45.0}]}""",
                            )
                        }
                        var outdoorBlackout = renderFrame(map, 1f / 60f)
                        repeat(14) { outdoorBlackout = renderFrame(map, 1.0f) }
                        assertTrue("pre-exit silence must enter stale=true before GPS re-acquisition", outdoorBlackout.position!!.stale)

                        tMs += 22_000L
                        val (exitLon, exitLat) = HardwareTestSupport.enuToLonLat(anchorLon, anchorLat, -50.0, -35.5)
                        val gpsRaw = session.call(
                            "position.sensors",
                            """{"radio":[{"timestamp_ms":$tMs,"lon":$exitLon,"lat":$exitLat,"accuracy_m":5.0,"source":"gnss_outdoor"}]}""",
                        )
                        val gpsObj = KnzJson.parseToJsonElement(gpsRaw).jsonObject
                        val gpsEst = gpsObj["estimate"]!!.jsonObject
                        assertEquals("crisp < 8 m outdoor GPS must fuse as radio", "radio", gpsEst["tier"]!!.jsonPrimitive.content)
                        assertEquals("crisp < 8 m outdoor GPS must be accepted", "accepted", gpsEst["radio"]!!.jsonObject["verdict"]!!.jsonPrimitive.content)
                        assertTrue(
                            "re-acquired outdoor GPS accuracy must be tight (<= 8.0 m)",
                            gpsEst["accuracy_m"]!!.jsonPrimitive.double <= 8.0,
                        )
                        val afterGps = renderFrame(map, 1f / 60f)
                        assertNotNull(afterGps.position)
                        assertFalse("crisp outdoor street-exit GPS fix must immediately clear stale=false", afterGps.position!!.stale)
                    }
                }
            }
        } finally {
            tempDir.deleteRecursively()
        }
    }
}
