package dev.kanizu.nav

import androidx.test.ext.junit.runners.AndroidJUnit4
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.KnzPackage
import dev.kanizu.nav.core.KnzSession
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.PositionResult
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.Verify
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import java.util.TimeZone
import kotlin.math.abs
import kotlin.math.hypot

/**
 * On-device Extreme Navigation Matrix exercising every available bundled and sideloaded
 * `.knznav` package through the real JNI `KnzSession`:
 *
 * - Automatically discovers deepest-basement <-> highest-floor / opposite-end routable POIs.
 * - Verifies `Fastest`, `StepFree`, `Indoor` (`prefer_indoor=true`), and `route.reverse` (`REV-SAFE`).
 * - Verifies MLIT 2026 escalator preference and honest physical `duration_s > 0`.
 * - Verifies paid/unpaid fare-zone integrity (zero `unpaid -> paid -> unpaid` shortcutting).
 * - Verifies simulated live-overlay elevator outage triggers clean alternate-lift reroute or
 *   ADR-05 `step_free_blocked_by_outage` with non-empty `blocking_asset_ids` (never stairs fallback).
 * - Verifies full Demo Walk progression along a multi-floor route reaches `arrived` cleanly.
 */
@RunWith(AndroidJUnit4::class)
class ExtremeNavigationMatrixTest {
    private val context get() = HardwareTestSupport.targetContext()

    private fun rfc3339Utc(unixMs: Long): String {
        val fmt = SimpleDateFormat("yyyy-MM-dd'T'HH:mm:ss.SSS'Z'", Locale.US)
        fmt.timeZone = TimeZone.getTimeZone("UTC")
        return fmt.format(Date(unixMs))
    }

    private fun planRaw(
        session: KnzSession,
        fromPoiId: String,
        toPoiId: String,
        profile: String,
        preferIndoor: Boolean = false,
        nowMs: Long = NOW_MS,
    ): Pair<RoutePlan, JsonObject> {
        val payload = buildJsonObject {
            putJsonObject("from") { put("poi_id", fromPoiId) }
            putJsonObject("to") { put("poi_id", toPoiId) }
            put("profile", profile)
            put("prefer_indoor", preferIndoor)
            put("now_unix_ms", nowMs)
            put("guidance", true)
        }
        val raw = session.call("route.plan", payload.toString())
        val obj = KnzJson.parseToJsonElement(raw).jsonObject
        val plan = KnzJson.decodeFromString<RoutePlan>(raw)
        return plan to obj
    }

    private fun reverseRaw(
        session: KnzSession,
        fromPoiId: String,
        toPoiId: String,
        profile: String,
        preferIndoor: Boolean = false,
        nowMs: Long = NOW_MS,
    ): Pair<RoutePlan, JsonObject> {
        val payload = buildJsonObject {
            putJsonObject("from") { put("poi_id", fromPoiId) }
            putJsonObject("to") { put("poi_id", toPoiId) }
            put("profile", profile)
            put("prefer_indoor", preferIndoor)
            put("now_unix_ms", nowMs)
            put("guidance", true)
        }
        val raw = session.call("route.reverse", payload.toString())
        val obj = KnzJson.parseToJsonElement(raw).jsonObject
        val plan = KnzJson.decodeFromString<RoutePlan>(raw)
        return plan to obj
    }

    private fun applyOutageOverlay(
        session: KnzSession,
        stationId: String,
        outageAssetIds: List<String>,
        overlaySeq: Long,
        nowMs: Long = NOW_MS,
    ) {
        require(overlaySeq >= 1L) { "overlaySeq must be >= 1 (got $overlaySeq)" }
        val overlay = buildJsonObject {
            put("station_id", stationId)
            put("overlay_seq", overlaySeq)
            put("generated_at", rfc3339Utc(nowMs - 30_000L + overlaySeq * 1_000L))
            put("valid_until", rfc3339Utc(nowMs + 900_000L))
            putJsonArray("outages") {
                for (id in outageAssetIds) {
                    addJsonObject {
                        put("asset_id", id)
                        put("status", "out_of_service")
                    }
                }
            }
        }
        val raw = session.call("overlay.apply", overlay.toString())
        val applied = KnzJson.parseToJsonElement(raw).jsonObject["applied"]?.jsonPrimitive?.content
        assertEquals(
            "overlay.apply (station=$stationId, overlay_seq=$overlaySeq, outages=$outageAssetIds) must be applied (raw=$raw)",
            "true",
            applied,
        )
    }

    private fun findExtremeRoutablePair(
        session: KnzSession,
        info: PackageInfo,
        pois: List<Poi>,
    ): Pair<Poi, Poi> {
        val levelZ = info.levels.associate { it.levelId to it.zM }
        val usable = pois.filter { !it.hidden && it.poiId.isNotBlank() && it.levelId.isNotBlank() }
        assertTrue("package ${info.stationId} must have >= 2 routable POIs", usable.size >= 2)

        // Sort POIs by elevation (lowest basement first, highest floor last), selecting up to 6
        // candidates from each extreme so disconnected outliers on real packages are skipped cleanly.
        val sortedByZ = usable.sortedBy { levelZ[it.levelId] ?: 0.0 }
        val lowest = sortedByZ.take(8)
        val highest = sortedByZ.takeLast(8).reversed()

        val candidates = mutableListOf<Triple<Poi, Poi, Double>>()
        for (a in lowest) {
            for (b in highest) {
                if (a.poiId == b.poiId) continue
                val dz = abs((levelZ[b.levelId] ?: 0.0) - (levelZ[a.levelId] ?: 0.0))
                val dx = (b.xyz.getOrNull(0) ?: 0.0) - (a.xyz.getOrNull(0) ?: 0.0)
                val dy = (b.xyz.getOrNull(1) ?: 0.0) - (a.xyz.getOrNull(1) ?: 0.0)
                // Prioritize maximum vertical span first, then horizontal span.
                candidates.add(Triple(a, b, dz * 100.0 + hypot(dx, dy)))
            }
        }
        candidates.sortByDescending { it.third }

        // Prefer a pair routable in BOTH forward and reverse directions (and StepFree when available)
        // so one-way real-station exits never false-fail REV-SAFE reverse checks.
        var bidirFastFallback: Pair<Poi, Poi>? = null
        var forwardOnlyFallback: Pair<Poi, Poi>? = null
        for ((from, to, _) in candidates.take(40)) {
            val (fast, _) = planRaw(session, from.poiId, to.poiId, "fastest")
            if (!fast.isRoute || fast.distanceM <= 1.0) continue
            if (forwardOnlyFallback == null) forwardOnlyFallback = from to to
            val (rev, _) = reverseRaw(session, from.poiId, to.poiId, "fastest")
            if (!rev.isRoute || rev.distanceM <= 1.0) continue
            if (bidirFastFallback == null) bidirFastFallback = from to to
            val (sf, _) = planRaw(session, from.poiId, to.poiId, "step_free")
            if (sf.isRoute) {
                return from to to
            }
        }
        return requireNotNull(bidirFastFallback ?: forwardOnlyFallback) {
            "no routable extreme POI pair found in package ${info.stationId}"
        }
    }

    private fun verifyPackage(file: File, label: String) {
        KnzPackage.open(file, Verify.Index).use { pkg ->
            val rawInfo = pkg.describe("info")
            val infoJson = KnzJson.parseToJsonElement(rawInfo).jsonObject
            val info = KnzJson.decodeFromString<PackageInfo>(rawInfo)
            val pois = KnzJson.decodeFromString<List<Poi>>(pkg.describe("pois"))
            assertTrue("$label: station must declare >= 1 floor", info.floors.isNotEmpty())

            KnzSession(pkg).use { session ->
                var overlaySeq = 0L
                // Clear overlay cleanly before testing baseline profiles.
                applyOutageOverlay(session, info.stationId, emptyList(), overlaySeq = ++overlaySeq)

                val (origin, dest) = findExtremeRoutablePair(session, info, pois)

                // 1. Fastest, StepFree, Indoor, and REV-SAFE reverse planning.
                val (fastest, _) = planRaw(session, origin.poiId, dest.poiId, "fastest")
                assertTrue("$label: Fastest (${origin.poiId} -> ${dest.poiId}) must route", fastest.isRoute)
                assertTrue("$label: Fastest must report honest duration_s > 0", fastest.durationS > 0.0 && fastest.durationS.isFinite())
                assertTrue("$label: Fastest must report distance_m > 0", fastest.distanceM > 0.0 && fastest.distanceM.isFinite())
                assertNotNull("$label: Fastest must produce guidance", fastest.guidance)
                assertTrue("$label: Fastest guidance must have steps", fastest.guidance!!.steps.isNotEmpty())

                // On the bundled synthetic interchange (`synthetic-interchange`), verify MLIT 2026
                // escalator preference between 1F and 3F (adjacent escalator preferred over stairs).
                if (info.stationId == "synthetic-interchange") {
                    val (escRoute, _) = planRaw(session, "poi-entrance-sw", "poi-platform-3", "fastest")
                    assertTrue("synthetic-interchange 1F->3F Fastest must succeed", escRoute.isRoute)
                    assertTrue("synthetic-interchange Fastest duration_s > 0", escRoute.durationS > 0.0)
                    val maneuvers = escRoute.guidance?.steps?.map { it.maneuver }.orEmpty()
                    assertTrue(
                        "MLIT 2026 Fastest must prefer escalators on 1F->3F ascent (maneuvers=$maneuvers)",
                        maneuvers.any { it.contains("escalator") },
                    )
                }

                val (indoor, _) = planRaw(session, origin.poiId, dest.poiId, "fastest", preferIndoor = true)
                assertTrue("$label: Indoor profile must route", indoor.isRoute)
                assertTrue("$label: Indoor must report honest duration_s > 0", indoor.durationS > 0.0)

                val (revFast, _) = reverseRaw(session, origin.poiId, dest.poiId, "fastest")
                assertTrue("$label: REV-SAFE reverse Fastest must route", revFast.isRoute)
                assertTrue("$label: REV-SAFE reverse Fastest duration_s > 0", revFast.durationS > 0.0)

                val (stepFree, _) = planRaw(session, origin.poiId, dest.poiId, "step_free")
                assertTrue(
                    "$label: StepFree must either route safely or return structured refusal (got ${stepFree.outcome})",
                    stepFree.isRoute || stepFree.outcome == "step_free_blocked_by_outage" || stepFree.outcome == "no_route",
                )
                if (stepFree.isRoute) {
                    assertTrue("$label: StepFree route must report stepFree=true", stepFree.stepFree)
                    val sfSteps = stepFree.guidance?.steps.orEmpty()
                    assertTrue(
                        "$label: StepFree route must NEVER contain stairs or escalators",
                        sfSteps.none { it.maneuver == "take_stairs" || it.maneuver == "take_escalator" },
                    )
                    val (revSf, _) = reverseRaw(session, origin.poiId, dest.poiId, "step_free")
                    if (revSf.isRoute) {
                        assertTrue("$label: REV-SAFE reverse StepFree must report stepFree=true", revSf.stepFree)
                        assertTrue(
                            "$label: REV-SAFE reverse StepFree must NEVER use stairs/escalators",
                            revSf.guidance?.steps.orEmpty().none { it.maneuver == "take_stairs" || it.maneuver == "take_escalator" },
                        )
                    }
                }

                // 2. Paid/unpaid fare-zone integrity (zero `unpaid -> paid -> unpaid` shortcutting),
                // gated strictly on packages that declare fare zones and excluding faregate/platform POIs.
                val hasFareZones = pois.any { !it.fareZoneId.isNullOrBlank() } ||
                    (infoJson["fare_zones"] as? JsonArray)?.isNotEmpty() == true
                val unpaidPois = pois.filter {
                    !it.hidden &&
                        it.fareZoneId.isNullOrBlank() &&
                        it.category != "platform" &&
                        it.category != "faregate"
                }
                if (hasFareZones && unpaidPois.size >= 2) {
                    val uFrom = unpaidPois.first()
                    val uTo = unpaidPois.last()
                    val (unpaidPlan, _) = planRaw(session, uFrom.poiId, uTo.poiId, "fastest")
                    if (unpaidPlan.isRoute && unpaidPlan.guidance?.summary != null) {
                        assertEquals(
                            "$label: unpaid-to-unpaid route (${uFrom.poiId} -> ${uTo.poiId}) must not shortcut through fare gates",
                            0,
                            unpaidPlan.guidance.summary.gates,
                        )
                    }
                }

                // 3. Simulated live-overlay elevator outage -> clean reroute OR ADR-05 StepFreeBlockedByOutage.
                if (stepFree.isRoute) {
                    val usedLiftAssets = stepFree.guidance?.steps.orEmpty()
                        .filter { it.maneuver == "take_elevator" && !it.assetId.isNullOrBlank() }
                        .mapNotNull { it.assetId }
                        .distinct()
                    if (usedLiftAssets.isNotEmpty()) {
                        val blockedSoFar = mutableListOf<String>()
                        var sawDetourOrBlocked = false
                        // Iteratively mark the elevator(s) used on the active StepFree route out of service
                        // until either a detour succeeds and then all lifts fail with StepFreeBlockedByOutage.
                        var currentLifts = usedLiftAssets
                        for (attempt in 0 until 6) {
                            blockedSoFar.addAll(currentLifts)
                            applyOutageOverlay(session, info.stationId, blockedSoFar.distinct(), overlaySeq = ++overlaySeq)
                            val (afterOutage, outageJson) = planRaw(session, origin.poiId, dest.poiId, "step_free")
                            if (afterOutage.outcome == "step_free_blocked_by_outage") {
                                sawDetourOrBlocked = true
                                val blamed = outageJson["blocking_asset_ids"]?.jsonArray
                                    ?.map { it.jsonPrimitive.content }
                                    .orEmpty()
                                assertTrue(
                                    "$label: ADR-05 StepFreeBlockedByOutage must include non-empty blocking_asset_ids",
                                    blamed.isNotEmpty(),
                                )
                                assertTrue(
                                    "$label: blamed assets ($blamed) must be a subset of out-of-service lifts ($blockedSoFar)",
                                    blamed.all { it in blockedSoFar },
                                )
                                break
                            } else if (afterOutage.isRoute) {
                                sawDetourOrBlocked = true
                                assertTrue("$label: rerouted StepFree must remain step_free=true", afterOutage.stepFree)
                                val detourSteps = afterOutage.guidance?.steps.orEmpty()
                                assertTrue(
                                    "$label: rerouted StepFree must never use stairs/escalators",
                                    detourSteps.none { it.maneuver == "take_stairs" || it.maneuver == "take_escalator" },
                                )
                                val nextLifts = detourSteps
                                    .filter { it.maneuver == "take_elevator" && !it.assetId.isNullOrBlank() }
                                    .mapNotNull { it.assetId }
                                    .distinct()
                                assertTrue(
                                    "$label: rerouted StepFree must avoid out-of-service lifts $blockedSoFar (used $nextLifts)",
                                    nextLifts.none { it in blockedSoFar },
                                )
                                if (nextLifts.isEmpty()) break // detoured via step-free ramp!
                                currentLifts = nextLifts
                            } else {
                                break
                            }
                        }
                        assertTrue("$label: elevator outage must trigger reroute or ADR-05 refusal", sawDetourOrBlocked)
                        // Restore healthy overlay before Demo Walk.
                        applyOutageOverlay(session, info.stationId, emptyList(), overlaySeq = ++overlaySeq)
                    }
                }

                // 4. Full Demo Walk progression along the multi-floor route -> reaches `arrived` cleanly.
                val (walkPlan, _) = planRaw(session, origin.poiId, dest.poiId, "fastest")
                assertTrue(walkPlan.isRoute)
                val totalM = walkPlan.guidance!!.totalM
                assertTrue("$label: route totalM must be > 0", totalM > 0.0)

                var tMs = NOW_MS
                session.call(
                    "nav.start",
                    """{"mode":"live","locale":"en","voice":"mute","profile":"fastest","now_ms":$tMs}""",
                )
                val observedLevels = linkedSetOf<String>()
                val stepsCount = 24
                var lastResult: PositionResult? = null
                for (i in 0..stepsCount) {
                    tMs += 1_000L
                    val progressM = (totalM * i.toDouble() / stepsCount.toDouble()).coerceIn(0.0, totalM)
                    val res = KnzJson.decodeFromString<PositionResult>(
                        session.call("position.scrub", """{"progress_m":$progressM,"timestamp_ms":$tMs}"""),
                    )
                    res.estimate?.levelId?.takeIf { it.isNotBlank() }?.let { observedLevels.add(it) }
                    lastResult = res
                }
                val finalResult = requireNotNull(lastResult) { "$label: Demo Walk must emit at least one PositionResult" }
                val finalNav = requireNotNull(finalResult.nav) { "$label: Demo Walk must emit NavState" }
                assertTrue(
                    "$label: full Demo Walk progression must reach Arrived (phase=${finalNav.phase.kind}, progress=${finalResult.routeProgress?.progressM}/$totalM)",
                    finalNav.phase.isArrived || (finalResult.routeProgress?.remainingM ?: 999.0) <= 1.0,
                )
                assertFalse("$label: Demo Walk must observe at least 1 valid floor", observedLevels.isEmpty())
                if (origin.levelId != dest.levelId) {
                    assertTrue(
                        "$label: multi-floor Demo Walk must traverse >= 2 floors (observed=$observedLevels)",
                        observedLevels.size >= 2,
                    )
                }
                session.call("route.clear", "")
            }
        }
    }

    @Test
    fun extreme_navigation_matrix_across_all_available_device_packages() {
        val entries = HardwareTestSupport.availablePackages(context)
        assertTrue("at least one bundled or sideloaded .knznav package must exist", entries.isNotEmpty())

        var verifiedCount = 0
        for (entry in entries) {
            val openable = Packages.openable(context, entry)
            assertTrue("package file must exist: ${openable.name}", openable.isFile)
            verifyPackage(openable, entry.title)
            verifiedCount++
        }

        HardwareTestSupport.reportPerf(
            testName = "extreme_nav_matrix",
            summary = "verifiedPackages=$verifiedCount (${entries.joinToString(",") { it.title }})",
            extras = mapOf("matrix_packages_verified" to verifiedCount.toString()),
        )
        assertEquals(entries.size, verifiedCount)
    }

    private companion object {
        const val NOW_MS = 1_800_000_000_000L
    }
}
