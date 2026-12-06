package dev.kanizu.nav.state

import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzException
import dev.kanizu.nav.core.KnzJson
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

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

fun estimateJson(x: Double, y: Double, seq: Long, level: String = "level-1f", floor: String = "1F") =
    """{"xyz":[$x,$y,0.0],"level_id":"$level","floor_short_name":"$floor","seq":$seq,"accuracy_m":1.5,"tier":"manual"}"""

/**
 * Answers session methods like the core does for the route above; records every call.
 * With [turnToB1f], the leg after the corner is on B1F: a trip that changes storey.
 */
class FakeSession(
    var stepFreeRefused: Boolean = false,
    var turnToB1f: Boolean = false,
    var routePlanErrorCode: String? = null,
    var searchHitsJson: String? = null,
    var categoriesJson: String = """{"has_zones":false,"chips":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":0,"is_quick":true},{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true}],"categories":[{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true},{"id":"exit","label":{"ja":"出口","en":"Exits"},"icon_id":"poi_default_gate","count":1,"is_quick":false}]}""",
) : JsonCaller {
    val calls = mutableListOf<Pair<String, JsonObject?>>()
    private var seq = 0L

    override fun call(method: String, payload: String): String {
        val body = payload.takeIf { it.isNotBlank() }?.let { KnzJson.parseToJsonElement(it).jsonObject }
        calls += method to body
        return when (method) {
            "position.pin" -> """{"estimate":${estimateJson(0.0, 0.0, ++seq)}}"""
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
                val (distance, guidance) = if (fromAtOrigin && toExit) 0.0 to ZERO_LENGTH_GUIDANCE_JSON else 70.0 to GUIDANCE_JSON
                when {
                    profile == "step_free" && stepFreeRefused -> """{"outcome":"step_free_blocked_by_outage","fence":{"package_generation":1,"overlay_revision":1}}"""
                    else -> """{"outcome":"route","distance_m":$distance,"duration_s":60.0,"profile":"$profile","step_free":${profile == "step_free"}${if (guided) ",\"guidance\":$guidance" else ""}}"""
                }
            }
            "position.scrub" -> {
                val p = body!!["progress_m"]!!.jsonPrimitive.content.toDouble()
                val (x, y) = if (p <= 30) 0.0 to p else (p - 30) to 30.0
                val estimate = if (turnToB1f && p > 30) estimateJson(x, y, ++seq, "level-b1f", "B1F") else estimateJson(x, y, ++seq)
                """{"estimate":$estimate,"route_progress":{"progress_m":$p,"remaining_m":${70 - p},"remaining_s":${(70 - p) / 1.2},"step_index":1,"state":"on_route","matched_xyz":[$x,$y,0.0]}}"""
            }
            "search.categories" -> categoriesJson
            "search.query" -> searchHitsJson ?: """{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","stanavi_icon":"poi_default_shop","level_id":"level-1f","score":80.0}]}"""
            "route.clear" -> """{"fence":{"package_generation":1,"overlay_revision":0}}"""
            else -> error("unexpected session method $method")
        }
    }

    fun count(method: String) = calls.count { it.first == method }
}

/** What `map.route_floors` reports for a trip that walks 1F, then takes the stairs down to B1F. */
const val ROUTE_FLOORS_JSON = """
{"floors":[
  {"leg_index":0,"level_id":"level-1f","floor_index":1,"short_name":"1F","prev_anchor":null,
   "next_anchor":{"east_m":40.0,"north_m":30.0,"to_level_id":"level-b1f","to_floor_index":0,"connector":"stairs"}},
  {"leg_index":1,"level_id":"level-b1f","floor_index":0,"short_name":"B1F",
   "prev_anchor":{"east_m":42.0,"north_m":30.0,"to_level_id":"level-1f","to_floor_index":1,"connector":"stairs"},"next_anchor":null}]}
"""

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
