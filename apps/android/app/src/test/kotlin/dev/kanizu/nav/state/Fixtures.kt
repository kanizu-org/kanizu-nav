package dev.kanizu.nav.state

import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzException
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.sensors.SessionDispatcher
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.rules.ExternalResource

/**
 * A straight-then-turn route on 1F of an invented station: 30 m north, then
 * 40 m east. Shaped like what `route.plan` returns, trimmed to what the shell reads.
 */
const val GUIDANCE_JSON = """
{"cumulative_m":[0.0,30.0,30.0,70.0],
 "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[40.0,30.0,0.0]}],
 "steps":[
  {"instruction":{"ja":"現在地から出発","en":"Start from your location"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
  {"instruction":{"ja":"30m進む","en":"Walk 30 m"},"maneuver":"continue","distance_m":30.0,"cumulative_m":30.0,"level_id":"level-1f"},
  {"instruction":{"ja":"右に曲がり40m進む","en":"Turn right, walk 40 m"},"maneuver":"turn","distance_m":40.0,"cumulative_m":70.0,"level_id":"level-1f"},
  {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":0.0,"cumulative_m":70.0,"level_id":"level-1f"}],
 "summary":{"distance_m":70.0,"duration_s":60.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":false}}
"""

const val PACKAGE_INFO_JSON = """
{"station_id":"synthetic","name":{"ja":"テスト駅","en":"Test Station"},"generation":1,"schema_version":"1.2",
 "levels":[{"level_id":"level-b1f","floor":0,"name":{"ja":"B1F","en":"B1F"},"short_name":"B1F","ordinal":-1,"z_m":-6.0},
           {"level_id":"level-1f","floor":1,"name":{"ja":"1F","en":"1F"},"short_name":"1F","ordinal":0,"z_m":0.0}],
 "floors":[{"canonical_level_id":"level-b1f","level_ids":["level-b1f"],"short_name":"B1F","z_m":-6.0},
           {"canonical_level_id":"level-1f","level_ids":["level-1f"],"short_name":"1F","z_m":0.0}],
 "some_future_field":{"ignored":true}}
"""

const val POIS_JSON = """
[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f","node_id":3,"xyz":[40.0,30.0,0.0],"step_free_reachable":true},
 {"poi_id":"poi-exit","name":{"ja":"南口","en":"South Exit"},"category":"exit","level_id":"level-1f","node_id":1,"xyz":[0.0,0.0,0.0],"step_free_reachable":true},
 {"poi_id":"poi-staff","name":{"ja":"事務室","en":"Office"},"category":"room","level_id":"level-1f","hidden":true}]
"""

/** What `route.plan` guides when the destination is the traveller's own node: start and arrive, no distance. */
const val ZERO_LENGTH_GUIDANCE_JSON = """
{"cumulative_m":[0.0],
 "points":[{"level":1,"xyz":[0.0,0.0,0.0]}],
 "steps":[
  {"instruction":{"ja":"現在地から出発","en":"Start from your location"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
  {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"}]}
"""

fun estimateJson(x: Double, y: Double, seq: Long, level: String = "level-1f", floor: String = "1F", headingDeg: Double? = null): String {
    val headingPart = headingDeg?.let { ""","heading_deg":$it""" } ?: ""
    return """{"xyz":[$x,$y,0.0],"level_id":"$level","floor_short_name":"$floor","seq":$seq,"accuracy_m":1.5$headingPart,"tier":"manual"}"""
}

/**
 * Answers session methods like the core does for the route above; records every call.
 * With [turnToB1f], the leg after the corner is on B1F: a trip that changes storey.
 */
class FakeSession(
    var stepFreeRefused: Boolean = false,
    var noRouteRefused: Boolean = false,
    var turnToB1f: Boolean = false,
    var routePlanErrorCode: String? = null,
    var searchHitsJson: String? = null,
    var navStateOverrideJson: String? = null,
    var guidanceOverrideJson: String? = null,
    var detourGuidanceJson: String? = null,
    var estimateHeadingDeg: Double? = null,
    var quickPickProgressM: Double = 35.0,
    var pinProgressM: Double = 42.0,
    var scanAnchorJson: String? = null,
    /** What every route (`route.plan`) and the active one (`route.warnings`) cannot vouch for. */
    var staleOverlay: Boolean = false,
    var widthUnverified: Boolean = false,
    /**
     * The core has withdrawn the route under a blocked trip, as it answers then: `route.warnings`
     * and `position.scrub` fail with `no_active_route`, `nav.step_through.*` with `invalid_state`,
     * and fixes measure no `route_progress`.
     */
    var noActiveRoute: Boolean = false,
    /** Where live sensors (`position.sensors`) put the traveller, instead of on the route. */
    var sensorFix: Pair<Double, Double>? = null,
    /** `nav.confirm_floor` fails with this error code, as the core does when it cannot place the traveller. */
    var confirmFloorErrorCode: String? = null,
    /** Replaces the `nav.start` reply (a stale preview the core replanned or refused). */
    var navStartJson: String? = null,
    /** `nav.start` fails with this error code, as the core does when no route is active. */
    var navStartErrorCode: String? = null,
    /** Extra members for `position.scrub` replies, such as a route replacement's `route_revision` and `guidance`. */
    var scrubExtraJson: String = "",
    /** Extra members for `position.pin` and `position.sensors` replies, such as the trip's `route_revision`. */
    var fixExtraJson: String = "",
    /** Replaces the `nav.reroute.accept` reply ("Try again" on a blocked trip). */
    var navRerouteAcceptJson: String? = null,
    /** Extra members for `nav.tick` replies, such as a `route_revision` moved elsewhere. */
    var navTickExtraJson: String = "",
    /** Replaces the `nav.guidance` reply, which otherwise is the guidance of the route last planned. */
    var navGuidanceJson: String? = null,
    var categoriesJson: String = """{"has_zones":false,"chips":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":0,"is_quick":true},{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true}],"categories":[{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true},{"id":"exit","label":{"ja":"出口","en":"Exits"},"icon_id":"poi_default_gate","count":1,"is_quick":false}]}""",
) : JsonCaller {
    val calls = mutableListOf<Pair<String, JsonObject?>>()
    private var seq = 0L
    private var navSeq = 0L
    private var navStep = 1
    private var navProgressM = 0.0
    private var navPaused = false
    private var navActive = false
    private var navLocale = "ja"
    private var routeRevision = 0L
    private var activeGuidance: JsonElement = JsonNull

    private fun navJson(
        phaseJson: String = if (navPaused) """{"kind":"paused","resume":"manual_or_auto"}"""
        else if (navProgressM >= 69.9) """{"kind":"arrived"}"""
        else """{"kind":"guiding","maneuver":$navStep,"stage":"cruise"}""",
        promptJson: String? = null,
    ): String {
        navStateOverrideJson?.let { return it }
        val remM = (70.0 - navProgressM).coerceAtLeast(0.0)
        val remS = remM / 1.3
        val pct = (navProgressM / 70.0).coerceIn(0.0, 1.0)
        val tone = if (navProgressM >= 69.9) "success" else "route"
        val primary = if (navLocale == "en") "Turn right at Cafe Sora" else "カフェ・ソラで右折"
        val promptPart = if (promptJson != null) ""","prompt":$promptJson""" else ""
        return """{"seq":${++navSeq},"fence":{"package_generation":1,"overlay_revision":0},"mode":"live","phase":$phaseJson,"confidence":"high","banner":{"glyph":"turn_right","countdown_m":${remM.toInt()},"approximate":false,"primary":{"text":"$primary","lang":"$navLocale"},"tone":"$tone","anchors":["poi-cafe",null],"anchor_ja":"カフェ・ソラ"},"hud":{"remaining_m":$remM,"remaining_s":$remS,"progress":$pct,"floor_changes_left":0,"strip":[{"level_id":"level-1f","short_name":"1F","share":1.0}],"strip_at":$pct}$promptPart,"cues":[],"step_index":$navStep,"step_count":4,"progress_m":$navProgressM,"locale":"$navLocale","voice":"mute"}"""
    }

    override fun call(method: String, payload: String): String {
        val body = payload.takeIf { it.isNotBlank() }?.let { KnzJson.parseToJsonElement(it).jsonObject }
        calls += method to body
        return withRouteRevision(method, body, reply(method, body))
    }

    /**
     * Adds `route_revision` where the core does (`Session::dispatch`): to every `nav.*` reply, to
     * `position.*` ones while there is a route or a trip, and to any that planned, replaced or cleared
     * the route, which moves it. A revision the test wrote into a reply is the core's from then on.
     */
    private fun withRouteRevision(method: String, body: JsonObject?, reply: String): String {
        if (listOf("nav.", "position.", "route.").none(method::startsWith)) return reply
        val out = KnzJson.parseToJsonElement(reply).jsonObject
        val replaced = when (method) {
            "route.clear" -> true
            // Planned without guidance, a route is only previewed: the active one stays.
            "route.plan" -> body?.get("guidance")?.jsonPrimitive?.content != "false"
            "nav.guidance" -> false
            else -> "guidance" in out
        }
        if (replaced) activeGuidance = out["guidance"] ?: JsonNull
        val written = out["route_revision"]?.jsonPrimitive?.long
        routeRevision = written ?: if (replaced) routeRevision + 1 else routeRevision
        val followsRoute = method.startsWith("nav.") || (method.startsWith("position.") && (navActive || activeGuidance != JsonNull))
        return if (replaced || followsRoute) JsonObject(out + ("route_revision" to JsonPrimitive(routeRevision))).toString() else reply
    }

    private fun reply(method: String, body: JsonObject?): String =
        when (method) {
            "position.pin" -> {
                val s = ++seq
                if (navActive && noActiveRoute) {
                    """{"estimate":${estimateJson(0.0, 0.0, s)},"nav":${navJson()}$fixExtraJson}"""
                } else if (navActive) {
                    val p = pinProgressM
                    navProgressM = p
                    val (x, y) = if (p <= 30.0) 0.0 to p else (p - 30.0) to 30.0
                    val rem = (70.0 - p).coerceAtLeast(0.0)
                    """{"estimate":${estimateJson(x, y, s)},"route_progress":{"progress_m":$p,"remaining_m":$rem,"remaining_s":${rem / 1.2},"step_index":2,"state":"on_route","matched_xyz":[$x,$y,0.0]},"nav":${navJson()}$fixExtraJson}"""
                } else {
                    """{"estimate":${estimateJson(0.0, 0.0, s)}}"""
                }
            }
            "position.quick_pick" -> {
                val s = ++seq
                val p = quickPickProgressM
                navProgressM = p
                val (x, y) = if (p <= 30.0) 0.0 to p else (p - 30.0) to 30.0
                val rem = (70.0 - p).coerceAtLeast(0.0)
                val navPart = if (navActive) ""","nav":${navJson()}""" else ""
                """{"estimate":${estimateJson(x, y, s)},"route_progress":{"progress_m":$p,"remaining_m":$rem,"remaining_s":${rem / 1.2},"step_index":2,"state":"on_route","matched_xyz":[$x,$y,0.0]}$navPart}"""
            }
            "route.plan" -> {
                routePlanErrorCode?.let { code ->
                    throw KnzException(
                        KnzException.ERROR,
                        """{"code":"$code","message":"simulated $code"}""".toByteArray(),
                    )
                }
                val profile = body!!["profile"]!!.jsonPrimitive.content
                val guided = body["guidance"]?.jsonPrimitive?.content != "false"
                val fromObj = body["from"]!!.jsonObject
                val fromAtOrigin = fromObj["poi_id"]?.jsonPrimitive?.content == "poi-exit" ||
                    (fromObj["x"]?.jsonPrimitive?.content == "0.0" && fromObj["y"]?.jsonPrimitive?.content == "0.0")
                val toExit = body["to"]!!.jsonObject["poi_id"]?.jsonPrimitive?.content == "poi-exit"
                val (distance, guidance) = if (fromAtOrigin && toExit) 0.0 to ZERO_LENGTH_GUIDANCE_JSON else 70.0 to (guidanceOverrideJson ?: GUIDANCE_JSON)
                when {
                    noRouteRefused -> """{"outcome":"no_route","fence":{"package_generation":1,"overlay_revision":1}}"""
                    profile == "step_free" && stepFreeRefused -> """{"outcome":"step_free_blocked_by_outage","fence":{"package_generation":1,"overlay_revision":1}}"""
                    else -> """{"outcome":"route","distance_m":$distance,"duration_s":60.0,"profile":"$profile","step_free":${profile == "step_free"},"stale_overlay_warning":$staleOverlay,"width_unverified":$widthUnverified${if (guided) ",\"guidance\":$guidance" else ""}}"""
                }
            }
            "route.warnings" -> {
                if (noActiveRoute) throw KnzException(KnzException.ERROR, """{"code":"no_active_route","message":"no route is active"}""".toByteArray())
                """{"stale_overlay_warning":$staleOverlay,"width_unverified":$widthUnverified}"""
            }
            "position.scrub" -> {
                if (noActiveRoute) throw KnzException(KnzException.ERROR, """{"code":"no_active_route","message":"there is no active guidance to scrub along"}""".toByteArray())
                val p = body!!["progress_m"]!!.jsonPrimitive.content.toDouble()
                navProgressM = p
                navStep = if (p < 30.0) 1 else if (p < 70.0) 2 else 3
                val (x, y) = if (p <= 30) 0.0 to p else (p - 30) to 30.0
                val estimate = if (turnToB1f && p > 30) estimateJson(x, y, ++seq, "level-b1f", "B1F", estimateHeadingDeg) else estimateJson(x, y, ++seq, headingDeg = estimateHeadingDeg)
                """{"estimate":$estimate,"route_progress":{"progress_m":$p,"remaining_m":${70 - p},"remaining_s":${(70 - p) / 1.2},"step_index":$navStep,"state":"on_route","matched_xyz":[$x,$y,0.0]},"nav":${navJson()}$scrubExtraJson}"""
            }
            "position.scan_anchor" -> scanAnchorJson ?: throw IllegalStateException("unknown_anchor")
            "position.confirm_floor" -> {
                val levelId = body?.get("level_id")?.jsonPrimitive?.content ?: "level-1f"
                val floorName = if (levelId == "level-b1f") "B1F" else "1F"
                """{"estimate":${estimateJson(0.0, 0.0, ++seq, level = levelId, floor = floorName)}}"""
            }
            "position.confirm_zone" -> """{"estimate":${estimateJson(0.0, 0.0, ++seq)}}"""
            "position.reset" -> "{}"
            "nav.start" -> {
                navStartErrorCode?.let { code ->
                    throw KnzException(KnzException.ERROR, """{"code":"$code","message":"simulated $code"}""".toByteArray())
                }
                navActive = true
                navPaused = false
                navProgressM = 0.0
                navStep = 1
                body?.get("locale")?.jsonPrimitive?.content?.let { navLocale = it }
                navStartJson ?: """{"nav":${navJson()}}"""
            }
            "nav.state" -> """{"nav":${navJson()}}"""
            "nav.tick" -> """{"nav":${navJson()}$navTickExtraJson}"""
            "nav.pause" -> {
                navPaused = true
                """{"nav":${navJson()}}"""
            }
            "nav.resume" -> {
                navPaused = false
                """{"nav":${navJson()}}"""
            }
            "nav.end" -> {
                navActive = false
                navPaused = false
                """{"nav":${navJson(phaseJson = """{"kind":"ended"}""")}}"""
            }
            "nav.step_through.next", "nav.step_through.prev" -> if (noActiveRoute) {
                throw KnzException(KnzException.ERROR, """{"code":"invalid_state","message":"a blocked trip has no step to page to"}""".toByteArray())
            } else if (method == "nav.step_through.next") {
                navStep = (navStep + 1).coerceAtMost(3)
                navProgressM = if (navStep == 2) 30.0 else 70.0
                """{"nav":${navJson()}}"""
            } else {
                navStep = (navStep - 1).coerceAtLeast(1)
                navProgressM = if (navStep == 1) 0.0 else 30.0
                """{"nav":${navJson()}}"""
            }
            "nav.confirm_floor" -> {
                confirmFloorErrorCode?.let { code ->
                    throw KnzException(KnzException.ERROR, """{"code":"$code","message":"simulated $code"}""".toByteArray())
                }
                """{"outcome":"route","nav":${navJson()},"guidance":$GUIDANCE_JSON}"""
            }
            "nav.guidance" -> navGuidanceJson ?: """{"guidance":$activeGuidance}"""
            "nav.reroute.accept" -> navRerouteAcceptJson ?: """{"outcome":"route","nav":${navJson()},"guidance":$GUIDANCE_JSON}"""
            "nav.reroute.decline" -> """{"nav":${navJson()}}"""
            "nav.confirm_arrival" -> {
                navProgressM = 70.0
                """{"nav":${navJson(phaseJson = """{"kind":"arrived"}""")}}"""
            }
            "nav.set_options" -> {
                body?.get("locale")?.jsonPrimitive?.content?.let { navLocale = it }
                val profile = body?.get("profile")?.jsonPrimitive?.content
                when {
                    noRouteRefused -> """{"outcome":"no_route","nav":${navJson()}}"""
                    profile == "step_free" && stepFreeRefused ->
                        """{"outcome":"step_free_blocked_by_outage","nav":${navJson(promptJson = """{"kind":"step_free_blocked"}""")}}"""
                    else -> """{"outcome":"route","nav":${navJson()},"guidance":$GUIDANCE_JSON}"""
                }
            }
            "route.reroute_avoiding" -> {
                val req = body?.get("request")?.jsonObject
                val profile = req?.get("profile")?.jsonPrimitive?.content ?: "fastest"
                when {
                    noRouteRefused -> """{"outcome":"no_route","fence":{"package_generation":1,"overlay_revision":2}}"""
                    profile == "step_free" && stepFreeRefused ->
                        """{"outcome":"step_free_blocked_by_outage","fence":{"package_generation":1,"overlay_revision":2}}"""
                    else -> {
                        navProgressM = 0.0
                        navStep = 1
                        val detour = detourGuidanceJson ?: GUIDANCE_JSON
                        """{"outcome":"route","distance_m":90.0,"duration_s":75.0,"profile":"$profile","step_free":${profile == "step_free"},"guidance":$detour}"""
                    }
                }
            }
            "asset.block" -> """{"asset_id":"${body?.get("asset_id")?.jsonPrimitive?.content.orEmpty()}","blocked":true,"fence":{"package_generation":1,"overlay_revision":1}}"""
            "position.sensors" -> {
                val s = ++seq
                val p = navProgressM
                val (x, y) = sensorFix ?: if (p <= 30.0) 0.0 to p else (p - 30.0) to 30.0
                val estimate = estimateJson(x, y, s, headingDeg = estimateHeadingDeg)
                val progress = if (noActiveRoute) "" else ""","route_progress":{"progress_m":$p,"remaining_m":${70 - p},"remaining_s":${(70 - p) / 1.2},"step_index":$navStep,"state":"on_route","matched_xyz":[$x,$y,0.0]}"""
                """{"estimate":$estimate$progress,"nav":${navJson()}$fixExtraJson}"""
            }
            "search.categories" -> categoriesJson
            "search.query" -> searchHitsJson ?: """{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","stanavi_icon":"poi_default_shop","level_id":"level-1f","score":80.0}]}"""
            "route.clear" -> """{"fence":{"package_generation":1,"overlay_revision":0}}"""
            "content.load_sidecar" -> {
                if (body?.get("path")?.jsonPrimitive?.content == BROKEN_SIDECAR) {
                    throw KnzException(KnzException.ERROR, """{"code":"not_a_zip","message":"simulated"}""".toByteArray())
                }
                sidecarLoaded = true
                contentSummaryJson(body?.get("lang")?.jsonPrimitive?.content ?: "en")
            }
            "content.summary" -> contentSummaryJson(body?.get("lang")?.jsonPrimitive?.content ?: "en")
            "content.clear_sidecar" -> {
                val was = sidecarLoaded
                sidecarLoaded = false
                """{"cleared":$was}"""
            }
            "content.image" -> if (sidecarLoaded && body?.get("poi_id")?.jsonPrimitive?.content == "poi-cafe") {
                """{"image":{"path":"images/cafe.jpg","base64":"AQID"}}"""
            } else {
                """{"image":null}"""
            }
            else -> error("unexpected session method $method")
        }

    /** Whether `content.load_sidecar` took a sidecar that is still loaded. */
    var sidecarLoaded = false

    /** What `content.summary` answers for the invented sidecar: the cafe only, its text in [lang]. */
    private fun contentSummaryJson(lang: String): String {
        if (!sidecarLoaded) return """{"loaded":false,"matched":0,"unmatched":0,"rejected_images":0,"records":[]}"""
        val summary = if (lang == "ja") "自家焙煎のコーヒー" else "House-roasted coffee"
        return """{"loaded":true,"matched":1,"unmatched":1,"rejected_images":0,"records":[{"poi_id":"poi-cafe","summary":"$summary","hours":"07:00-21:00","hero_image":"images/cafe.jpg","badges":["wifi","power"]}]}"""
    }

    fun count(method: String) = calls.count { it.first == method }

    fun last(method: String) = calls.lastOrNull { it.first == method }?.second
}

/**
 * How a controller under test reaches its [FakeSession]: directly, or with [throughDispatcher] as in
 * the app, through a [SessionDispatcher] (closed after the test).
 */
class SessionRule(private val throughDispatcher: Boolean) : ExternalResource() {
    private val dispatchers = mutableListOf<SessionDispatcher>()

    fun open(session: FakeSession): JsonCaller =
        if (throughDispatcher) SessionDispatcher(session).also { dispatchers += it } else session

    override fun after() = dispatchers.forEach { it.close() }
}

/** A sidecar path [FakeSession] refuses as not a zip. */
const val BROKEN_SIDECAR = "/sidecars/broken.sidecar.zip"

/** What `map.route_floors` reports for a trip that walks 1F, then takes the stairs down to B1F. */
const val ROUTE_FLOORS_JSON = """
{"floors":[
  {"leg_index":0,"level_id":"level-1f","floor_index":1,"short_name":"1F","prev_anchor":null,
   "next_anchor":{"east_m":40.0,"north_m":30.0,"to_level_id":"level-b1f","to_floor_index":0,"connector":"stairs"}},
  {"leg_index":1,"level_id":"level-b1f","floor_index":0,"short_name":"B1F",
   "prev_anchor":{"east_m":42.0,"north_m":30.0,"to_level_id":"level-1f","to_floor_index":1,"connector":"stairs"},"next_anchor":null}]}
"""

/** What [FakeMap] answers for a pick on an empty stretch of 1F floor. */
const val FLOOR_PICK_JSON = """{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"""

/** The traveller pins where they are by hand: a tap on the map with teleport armed. */
fun StationController.pinByHand(map: FakeMap) {
    map.pickJson = FLOOR_PICK_JSON
    armTeleport()
    onMapTap(10f, 20f)
}

/** Records map calls; answers picks with [pickJson], and any method in [responses] with its answer. */
class FakeMap(var pickJson: String = """{"hit":null}""") : JsonCaller {
    val calls = mutableListOf<Pair<String, JsonObject?>>()
    val responses = mutableMapOf<String, String>()

    override fun call(method: String, payload: String): String {
        calls += method to payload.takeIf { it.isNotBlank() }?.let { KnzJson.parseToJsonElement(it).jsonObject }
        responses[method]?.let { return it }
        return if (method == "map.pick") pickJson else """{"active_floor":1,"level_id":"level-1f","mode":"plan_2d"}"""
    }

    fun last(method: String) = calls.lastOrNull { it.first == method }?.second

    fun count(method: String) = calls.count { it.first == method }
}
