package dev.kanizu.nav.state

import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.TransitionState
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.floatOrNull
import kotlinx.serialization.json.jsonObject
import java.io.File
import java.io.InputStream
import java.util.zip.ZipFile
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

private const val CONNECTOR_LEVEL_EPS_M = 0.25f
private const val CONNECTOR_VIEWS_SCHEMA_VERSION = 1
private const val CONNECTOR_VIEWS_DEFAULT_ENTRY = "3d/connector_views.json"
private const val GRAPH_DEFAULT_ENTRY = "network/graph.json"
private const val CONNECTOR_COORDINATE_FRAME = "local_z_up_m"
private const val MAX_JSON_DEPTH = 64
private const val MAX_JSON_STRING_BYTES = 1 shl 20

private val SUPPORTED_VIEW_KINDS = setOf("elevator", "escalator", "stairs", "ramp")
private val connectorMetadataJson = Json { ignoreUnknownKeys = true }

private fun JsonObject.optString(key: String): String? =
    (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull

private fun JsonObject.optStrictInt(key: String): Int? =
    (this[key] as? JsonPrimitive)?.takeIf { !it.isString }?.contentOrNull?.toIntOrNull()

/**
 * Authored or graph-synthesized stop entry, converted into world glTF Y-up elevation
 * (relative to `manifest.anchor.elev_m`, matching `knz-scene::ConnectorStop`).
 */
data class ConnectorViewStop(
    val levelId: String,
    val ordinal: Int,
    val yM: Float,
    val doorBearingDeg: Float? = null,
)

/** Per-connector cutaway metadata from `3d/connector_views.json` or synthesized from `network/graph.json`. */
data class ConnectorViewEntry(
    val assetId: String,
    val kind: String,
    val stops: List<ConnectorViewStop>,
    val lowerLevelId: String? = null,
    val upperLevelId: String? = null,
    val edgeKeys: List<String> = emptyList(),
    val authored: Boolean = true,
) {
    /** Matches `knz-scene` stop lookup: exact `level_id` first, then elevation within 0.25 m. */
    fun stopFor(levelId: String, yM: Float?): ConnectorViewStop? =
        stops.firstOrNull { it.levelId == levelId }
            ?: yM?.let { y -> stops.firstOrNull { abs(it.yM - y) <= CONNECTOR_LEVEL_EPS_M } }
}

/**
 * Package-scoped index of `3d/connector_views.json` (or zero-schema graph-bearing fallback) loaded
 * once off the UI thread from the verified `.knznav` archive at package open, so door-side and
 * stop/pass-through guidance never depends on whether the 3D PiP overlay has been rendered.
 */
data class ConnectorViewsIndex(
    val anchorElevM: Double = 0.0,
    val byAssetId: Map<String, ConnectorViewEntry> = emptyMap(),
    val byEdgeKey: Map<String, ConnectorViewEntry> = emptyMap(),
    val views: List<ConnectorViewEntry> = emptyList(),
    val authored: Boolean = false,
) {
    /**
     * Fallback lookup matching a pair of levels (in either vertical direction) and optional
     * connector kind, mirroring `knz-scene::ConnectorViews::by_level_pair`.
     */
    internal fun byLevelPairMatches(
        levelA: String,
        levelB: String,
        kind: String?,
        canonicalOf: (String) -> String = { it },
    ): List<ConnectorViewEntry> {
        val canonA = canonicalOf(levelA)
        val canonB = canonicalOf(levelB)
        fun same(id: String?, targetRaw: String, targetCanon: String): Boolean =
            id != null && (id == targetRaw || canonicalOf(id) == targetCanon)

        return views.filter { v ->
            val kindOk = kind == null || v.kind == kind
            if (!kindOk) return@filter false
            val direct =
                (same(v.lowerLevelId, levelA, canonA) && same(v.upperLevelId, levelB, canonB)) ||
                    (same(v.lowerLevelId, levelB, canonB) && same(v.upperLevelId, levelA, canonA))
            val viaStops =
                v.stops.any { same(it.levelId, levelA, canonA) } &&
                    v.stops.any { same(it.levelId, levelB, canonB) }
            direct || viaStops
        }
    }

    companion object {
        val EMPTY = ConnectorViewsIndex()

        /**
         * Reads `manifest.json` (`anchor.elev_m`, `entries.connector_views`, `entries.graph`) and
         * loads authored connector views when present (falling back to `"3d/connector_views.json"`
         * when `manifest.entries.connector_views` is omitted or `null`, matching
         * `knz-scene::ConnectorViews::from_package`). When no authored entry exists in the archive,
         * extracts schema 1.4 vertical connector bearings narrowly from `network/graph.json` in a
         * single streaming pass without materializing walking edges.
         */
        fun loadFromPackage(file: File, station: PackageInfo? = null): ConnectorViewsIndex = runCatching {
            ZipFile(file).use { zip ->
                val manifestEntry = zip.getEntry("manifest.json") ?: return EMPTY
                val manifestText = zip.getInputStream(manifestEntry).bufferedReader().use { it.readText() }
                val manifestObj = connectorMetadataJson.parseToJsonElement(manifestText).jsonObject
                val anchorElevM = (manifestObj["anchor"] as? JsonObject)
                    ?.get("elev_m")
                    ?.let { it as? JsonPrimitive }
                    ?.doubleOrNull
                    ?.takeIf { it.isFinite() }
                    ?: 0.0
                val entriesObj = manifestObj["entries"] as? JsonObject
                val manifestCvPath = entriesObj?.optString("connector_views")?.takeIf { it.isNotBlank() }
                val cvEntryPath = if (manifestCvPath != null) {
                    manifestCvPath.takeIf { zip.getEntry(it) != null }
                } else {
                    CONNECTOR_VIEWS_DEFAULT_ENTRY.takeIf { zip.getEntry(it) != null }
                }
                if (cvEntryPath != null) {
                    val viewsEntry = zip.getEntry(cvEntryPath) ?: return ConnectorViewsIndex(anchorElevM = anchorElevM)
                    val viewsText = zip.getInputStream(viewsEntry).bufferedReader().use { it.readText() }
                    return parseJson(viewsText, anchorElevM = anchorElevM)
                }

                // Zero-schema fallback: synthesize connector views from manifest.entries.network_graph
                // (defaulting to "network/graph.json" when omitted or null, matching manifest.rs:551, 794).
                val graphPath = entriesObj?.optString("network_graph")?.takeIf { it.isNotBlank() }
                    ?: GRAPH_DEFAULT_ENTRY
                val graphEntry = zip.getEntry(graphPath) ?: return ConnectorViewsIndex(anchorElevM = anchorElevM)
                val levelLookup = buildLevelLookup(station, manifestObj, anchorElevM)
                if (levelLookup.isGuaranteedSingleFloor()) {
                    return ConnectorViewsIndex(anchorElevM = anchorElevM, authored = false)
                }
                zip.getInputStream(graphEntry).use { stream ->
                    synthesizeFromGraphStream(stream, levelLookup, anchorElevM)
                }
            }
        }.getOrDefault(EMPTY)

        internal fun parseJson(jsonText: String, anchorElevM: Double = 0.0): ConnectorViewsIndex {
            val root = runCatching { connectorMetadataJson.parseToJsonElement(jsonText).jsonObject }.getOrNull()
                ?: return EMPTY
            val schemaVersion = root.optStrictInt("schema_version") ?: return EMPTY
            if (schemaVersion != CONNECTOR_VIEWS_SCHEMA_VERSION) {
                return EMPTY
            }
            val coordFrame = root["coordinate_frame"]
            if (coordFrame != null && coordFrame !is JsonNull) {
                val cf = (coordFrame as? JsonPrimitive)?.takeIf { it.isString }?.contentOrNull ?: return EMPTY
                if (cf != CONNECTOR_COORDINATE_FRAME) return EMPTY
            }
            val frameEl = root["frame"]
            val frameZ = when {
                frameEl == null || frameEl is JsonNull -> null
                frameEl is JsonObject -> frameEl.optString("z")
                else -> return EMPTY
            }
            val zShift = if (zIsDatumAbsolute(frameZ)) -anchorElevM else 0.0
            val rawViews = (root["views"] as? JsonArray) ?: return ConnectorViewsIndex(anchorElevM = anchorElevM, authored = true)
            val views = ArrayList<ConnectorViewEntry>(rawViews.size)
            val byAsset = LinkedHashMap<String, ConnectorViewEntry>(rawViews.size)
            val byEdgeKey = LinkedHashMap<String, ConnectorViewEntry>()
            for (elem in rawViews) {
                val obj = elem as? JsonObject ?: continue
                val assetId = obj.optString("asset_id")?.takeIf { it.isNotBlank() } ?: continue
                val kind = obj.optString("kind")?.takeIf { it in SUPPORTED_VIEW_KINDS } ?: continue
                val edgeKeys = (obj["edge_keys"] as? JsonArray)
                    ?.mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.contentOrNull?.takeIf { k -> k.isNotBlank() } }
                    .orEmpty()
                val lowerLevelId = (obj["lower"] as? JsonObject)?.optString("level_id")?.takeIf { it.isNotBlank() }
                val upperLevelId = (obj["upper"] as? JsonObject)?.optString("level_id")?.takeIf { it.isNotBlank() }
                val rawStops = (obj["stops"] as? JsonArray).orEmpty()
                val stops = buildList(rawStops.size) {
                    for (stopElem in rawStops) {
                        val s = stopElem as? JsonObject ?: continue
                        val levelId = s.optString("level_id")?.takeIf { it.isNotBlank() } ?: continue
                        val ordinal = s.optStrictInt("ordinal") ?: 0
                        val zM = (s["z_m"] as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull?.takeIf { it.isFinite() } ?: continue
                        val bearing = (s["door_bearing_deg"] as? JsonPrimitive)?.takeIf { !it.isString }?.floatOrNull
                            ?.takeIf { it.isFinite() }
                            ?.let(::normalizeBearingDeg)
                        add(
                            ConnectorViewStop(
                                levelId = levelId,
                                ordinal = ordinal,
                                yM = (zM + zShift).toFloat(),
                                doorBearingDeg = bearing,
                            ),
                        )
                    }
                }.sortedWith(compareBy<ConnectorViewStop> { it.yM }.thenBy { it.ordinal })
                val entry = ConnectorViewEntry(
                    assetId = assetId,
                    kind = kind,
                    stops = stops,
                    lowerLevelId = lowerLevelId ?: stops.firstOrNull()?.levelId,
                    upperLevelId = upperLevelId ?: stops.lastOrNull()?.levelId,
                    edgeKeys = edgeKeys,
                    authored = true,
                )
                views += entry
                // First-wins duplicate asset_id & edge_keys semantics matching Rust HashMap::entry().or_insert().
                byAsset.putIfAbsent(assetId, entry)
                for (ek in edgeKeys) {
                    byEdgeKey.putIfAbsent(ek, entry)
                }
            }
            return ConnectorViewsIndex(
                anchorElevM = anchorElevM,
                byAssetId = byAsset,
                byEdgeKey = byEdgeKey,
                views = views,
                authored = true,
            )
        }

        private fun zIsDatumAbsolute(frameZ: String?): Boolean = frameZ in setOf(
            "tp_m",
            "up_m_tp",
            "z_m_tp",
            "elevation_m",
            "datum_m",
            "absolute_m",
        )

        internal fun normalizeBearingDeg(deg: Float): Float {
            val b = ((deg % 360f) + 360f) % 360f
            return if (b >= 360f || b == 0f) 0f else b
        }
    }
}

private data class LevelMeta(
    val canonicalLevelId: String,
    val ordinal: Int,
    val yM: Float,
)

private data class LevelLookup(
    val byId: Map<String, LevelMeta>,
) {
    fun meta(levelId: String): LevelMeta? = byId[levelId]

    /** True when the package declares levels/floors and every declared level lies on one storey. */
    fun isGuaranteedSingleFloor(): Boolean {
        if (byId.isEmpty()) return false
        var refCanon: String? = null
        var refY = 0f
        for (m in byId.values) {
            if (refCanon == null) {
                refCanon = m.canonicalLevelId
                refY = m.yM
            } else if (m.canonicalLevelId != refCanon || abs(m.yM - refY) > CONNECTOR_LEVEL_EPS_M) {
                return false
            }
        }
        return true
    }
}

private fun buildLevelLookup(
    station: PackageInfo?,
    manifestObj: JsonObject,
    anchorElevM: Double,
): LevelLookup {
    val byId = LinkedHashMap<String, LevelMeta>()
    if (station != null && station.levels.isNotEmpty()) {
        val floorByMember = HashMap<String, Pair<String, Double>>()
        for (floor in station.floors) {
            floorByMember[floor.canonicalLevelId] = floor.canonicalLevelId to floor.zM
            for (member in floor.levelIds) {
                floorByMember[member] = floor.canonicalLevelId to floor.zM
            }
        }
        val ordinalById = station.levels.associate { it.levelId to it.ordinal }
        for (lvl in station.levels) {
            val floorInfo = floorByMember[lvl.levelId]
            val canonId = floorInfo?.first ?: lvl.levelId
            val zM = floorInfo?.second ?: lvl.zM
            byId[lvl.levelId] = LevelMeta(
                canonicalLevelId = canonId,
                ordinal = ordinalById[canonId] ?: lvl.ordinal,
                yM = (zM - anchorElevM).toFloat(),
            )
        }
        return LevelLookup(byId)
    }

    // Fallback when called without PackageInfo (e.g. standalone loadFromPackage(file)).
    val rawLevels = (manifestObj["levels"] as? JsonArray).orEmpty()
    val rawFloors = (manifestObj["floors"] as? JsonArray).orEmpty()
    data class FloorCanon(val canonId: String, val zM: Double, val ordinal: Int?)
    val canonicalById = HashMap<String, FloorCanon>()
    for (flElem in rawFloors) {
        val fl = flElem as? JsonObject ?: continue
        val zM = (fl["z_m"] as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull?.takeIf { it.isFinite() } ?: continue
        val canonId = fl.optString("canonical_level_id")
            ?: fl.optString("level_id")
            ?: fl.optString("id")
        val floorOrd = fl.optStrictInt("ordinal")
        val memberIds = (fl["level_ids"] as? JsonArray)
            ?.mapNotNull { (it as? JsonPrimitive)?.takeIf { p -> p.isString }?.contentOrNull }
            .orEmpty()
        val chosenCanon = canonId ?: memberIds.firstOrNull() ?: continue
        val info = FloorCanon(chosenCanon, zM, floorOrd)
        canonicalById[chosenCanon] = info
        for (m in memberIds) canonicalById[m] = info
    }
    for (lvlElem in rawLevels) {
        val lvl = lvlElem as? JsonObject ?: continue
        val id = lvl.optString("level_id") ?: lvl.optString("id") ?: continue
        val canon = canonicalById[id]
        val ordinal = lvl.optStrictInt("ordinal") ?: canon?.ordinal ?: 0
        val zM = (lvl["z_m"] as? JsonPrimitive)?.takeIf { !it.isString }?.doubleOrNull?.takeIf { it.isFinite() } ?: 0.0
        byId[id] = LevelMeta(
            canonicalLevelId = canon?.canonId ?: id,
            ordinal = ordinal,
            yM = ((canon?.zM ?: zM) - anchorElevM).toFloat(),
        )
    }
    for ((id, info) in canonicalById) {
        byId.putIfAbsent(
            id,
            LevelMeta(
                canonicalLevelId = info.canonId,
                ordinal = info.ordinal ?: 0,
                yM = (info.zM - anchorElevM).toFloat(),
            ),
        )
    }
    return LevelLookup(byId)
}

private data class RawConnectorEdge(
    val id: Long,
    val from: Long,
    val to: Long,
    val kind: String,
    val assetId: String?,
    val connectorId: String?,
    val stairAssemblyId: String?,
    val unitId: String?,
    val key: String?,
    val startBearingDeg: Float?,
    val endBearingDeg: Float?,
) {
    val authoredKey: String? get() = assetId ?: connectorId ?: stairAssemblyId
}

/**
 * Streams `network_graph` extracting ONLY node levels/kinds and vertical connector edges
 * (`elevator`, `escalator`, `stairs`, `ramp`), skipping walking edges and geometry arrays in O(1)
 * memory, then runs the exact `knz-core::assign_assets` + `knz-scene::synthesize_from_package`
 * grouping and bearing rules (preserving bearing-less express and anonymous shafts).
 */
private fun synthesizeFromGraphStream(
    stream: InputStream,
    levels: LevelLookup,
    anchorElevM: Double,
): ConnectorViewsIndex {
    val scanner = MiniJsonScanner(stream)
    val levelNames = ArrayList<String>(16)
    val nodes = PrimitiveNodeTable()
    val connectorEdges = ArrayList<RawConnectorEdge>()

    scanner.expectChar('{')
    var firstTop = true
    while (true) {
        val ch = scanner.peekNonWs()
        if (ch == '}') {
            scanner.readByte()
            break
        }
        if (!firstTop) scanner.expectChar(',')
        firstTop = false
        val fieldTag = scanner.readFieldKeyTag()
        scanner.expectChar(':')
        when (fieldTag) {
            FIELD_NODES -> scanNodesArray(scanner, levelNames, nodes)
            FIELD_EDGES -> scanEdgesArray(scanner, connectorEdges)
            else -> scanner.skipValue(0)
        }
    }

    if (connectorEdges.isEmpty()) {
        return ConnectorViewsIndex(anchorElevM = anchorElevM, authored = false)
    }

    // Filter out dangling edges whose endpoints are missing from nodes (matching graph.rs:705).
    val validEdges = connectorEdges.filter { nodes.contains(it.from) && nodes.contains(it.to) }
    if (validEdges.isEmpty()) {
        return ConnectorViewsIndex(anchorElevM = anchorElevM, authored = false)
    }

    // Exact `knz-core::assign_assets` union-find grouping for unauthored elevator shafts:
    // smaller index becomes the root so group identity is input-order stable (graph.rs:483).
    val parent = IntArray(validEdges.size) { it }
    fun find(x: Int): Int {
        var cur = x
        while (parent[cur] != cur) {
            parent[cur] = parent[parent[cur]]
            cur = parent[cur]
        }
        return cur
    }
    fun union(a: Int, b: Int) {
        val ra = find(a)
        val rb = find(b)
        if (ra != rb) {
            if (ra < rb) parent[rb] = ra else parent[ra] = rb
        }
    }

    val carAtNode = HashMap<Long, Int>()
    for ((i, e) in validEdges.withIndex()) {
        if (e.authoredKey != null || e.kind != "elevator") continue
        if (nodes.isElevator(e.from)) {
            val other = carAtNode[e.from]
            if (other != null) union(other, i) else carAtNode[e.from] = i
        }
        if (nodes.isElevator(e.to)) {
            val other = carAtNode[e.to]
            if (other != null) union(other, i) else carAtNode[e.to] = i
        }
    }

    val shaftKey = HashMap<Int, String>()
    for ((i, e) in validEdges.withIndex()) {
        if (e.authoredKey != null || e.kind != "elevator") continue
        val root = find(i)
        val unit = e.unitId
        if (unit != null) {
            val best = shaftKey[root]
            if (best == null || unit < best) shaftKey[root] = unit
        }
    }
    val shaftEdgeKey = HashMap<Int, String>()
    for ((i, e) in validEdges.withIndex()) {
        if (e.authoredKey != null || e.kind != "elevator") continue
        val root = find(i)
        val key = e.key
        if (root !in shaftKey && key != null) {
            val best = shaftEdgeKey[root]
            if (best == null || key < best) shaftEdgeKey[root] = key
        }
    }
    shaftKey.putAll(shaftEdgeKey)

    data class AssetBucket(
        val key: String,
        val kind: String,
        val edges: MutableList<RawConnectorEdge> = ArrayList(),
    )

    val buckets = ArrayList<AssetBucket>()
    val bucketByKey = LinkedHashMap<String, Int>()
    val extraAliases = ArrayList<Pair<Int, String>>()

    for ((i, e) in validEdges.withIndex()) {
        val named = when {
            e.authoredKey != null -> e.authoredKey
            e.kind == "elevator" -> shaftKey[find(i)]
            else -> e.unitId ?: e.key
        }
        val keyEdge = if (e.kind == "elevator") find(i) else i
        val canonicalKey = named ?: "edge:${validEdges[keyEdge].id}"
        val bucketIdx = bucketByKey.getOrPut(canonicalKey) {
            buckets += AssetBucket(key = canonicalKey, kind = e.kind)
            buckets.lastIndex
        }
        buckets[bucketIdx].edges += e
        for (alias in listOfNotNull(e.assetId, e.connectorId, e.stairAssemblyId, e.key, e.unitId, "edge:${e.id}")) {
            extraAliases += bucketIdx to alias
        }
    }

    // Exact `knz-scene::ConnectorViews::synthesize_from_package` stop & bearing aggregation:
    // keep ALL vertical connector views (including bearing-less express/anonymous shafts) so every
    // real asset resolves to its own identity instead of borrowing a sibling elevator's metadata.
    val views = ArrayList<ConnectorViewEntry>(buckets.size)
    val byAsset = LinkedHashMap<String, ConnectorViewEntry>(buckets.size)
    val byEdgeKey = LinkedHashMap<String, ConnectorViewEntry>()
    val viewByBucket = HashMap<Int, ConnectorViewEntry>(buckets.size)

    for ((bucketIdx, bucket) in buckets.withIndex()) {
        val edgeKeys = ArrayList<String>()
        var lowerCanon: String? = null
        var lowerY = Float.POSITIVE_INFINITY
        var upperCanon: String? = null
        var upperY = Float.NEGATIVE_INFINITY

        data class MutableStop(val canonId: String, val ordinal: Int, val yM: Float, var bearingDeg: Float?)
        val stopList = ArrayList<MutableStop>()

        fun recordStop(levelId: String, bearing: Float?) {
            val meta = levels.meta(levelId)
            val canonId = meta?.canonicalLevelId ?: levelId
            val yM = meta?.yM ?: 0f
            val ordinal = meta?.ordinal ?: 0
            if (lowerCanon == null || yM < lowerY) {
                lowerCanon = canonId
                lowerY = yM
            }
            if (upperCanon == null || yM > upperY) {
                upperCanon = canonId
                upperY = yM
            }
            if (bucket.kind == "elevator") {
                val existing = stopList.firstOrNull { it.canonId == canonId }
                if (existing != null) {
                    if (existing.bearingDeg == null && bearing != null) {
                        existing.bearingDeg = bearing
                    }
                } else {
                    stopList += MutableStop(canonId = canonId, ordinal = ordinal, yM = yM, bearingDeg = bearing)
                }
            }
        }

        for (e in bucket.edges) {
            if (e.key != null && e.key !in edgeKeys) edgeKeys += e.key
            val fromIdx = nodes.levelIndex(e.from)
            val toIdx = nodes.levelIndex(e.to)
            if (fromIdx < 0 || toIdx < 0) continue
            recordStop(levelNames[fromIdx], e.startBearingDeg)
            recordStop(levelNames[toIdx], e.endBearingDeg)
        }

        val lo = lowerCanon ?: continue
        val hi = upperCanon ?: continue
        if (lo == hi && abs(upperY - lowerY) <= CONNECTOR_LEVEL_EPS_M) continue

        stopList.sortWith(compareBy<MutableStop> { it.yM }.thenBy { it.ordinal })
        val stops = stopList.map {
            ConnectorViewStop(
                levelId = it.canonId,
                ordinal = it.ordinal,
                yM = it.yM,
                doorBearingDeg = it.bearingDeg,
            )
        }
        val view = ConnectorViewEntry(
            assetId = bucket.key,
            kind = bucket.kind,
            stops = stops,
            lowerLevelId = lo,
            upperLevelId = hi,
            edgeKeys = edgeKeys,
            authored = false,
        )
        views += view
        viewByBucket[bucketIdx] = view
        byAsset.putIfAbsent(view.assetId, view)
        for (ek in edgeKeys) {
            byEdgeKey.putIfAbsent(ek, view)
        }
    }

    // Secondary aliases (matching graph.rs:1146-1157) never shadow canonical keys.
    for ((bucketIdx, alias) in extraAliases) {
        val view = viewByBucket[bucketIdx] ?: continue
        byAsset.putIfAbsent(alias, view)
    }

    return ConnectorViewsIndex(
        anchorElevM = anchorElevM,
        byAssetId = byAsset,
        byEdgeKey = byEdgeKey,
        views = views,
        authored = false,
    )
}

/** Compact open-addressed table mapping `nodeId -> (levelIndex shl 1) | isElevatorBit` without Long boxing. */
private class PrimitiveNodeTable(initialCapacity: Int = 256) {
    private var cap = initialCapacity
    private var mask = cap - 1
    private var size = 0
    private var keys = LongArray(cap)
    private var vals = IntArray(cap) { -1 }

    fun put(id: Long, levelIdx: Int, isElevator: Boolean) {
        if ((size + 1) * 4 >= cap * 3) rehash()
        var slot = mix(id) and mask
        while (vals[slot] != -1) {
            if (keys[slot] == id) {
                vals[slot] = (levelIdx shl 1) or (if (isElevator) 1 else 0)
                return
            }
            slot = (slot + 1) and mask
        }
        keys[slot] = id
        vals[slot] = (levelIdx shl 1) or (if (isElevator) 1 else 0)
        size++
    }

    fun contains(id: Long): Boolean = lookup(id) != -1

    fun levelIndex(id: Long): Int {
        val v = lookup(id)
        return if (v == -1) -1 else v ushr 1
    }

    fun isElevator(id: Long): Boolean {
        val v = lookup(id)
        return v != -1 && (v and 1) != 0
    }

    private fun lookup(id: Long): Int {
        var slot = mix(id) and mask
        while (true) {
            val v = vals[slot]
            if (v == -1) return -1
            if (keys[slot] == id) return v
            slot = (slot + 1) and mask
        }
    }

    private fun rehash() {
        val oldKeys = keys
        val oldVals = vals
        cap = cap shl 1
        mask = cap - 1
        keys = LongArray(cap)
        vals = IntArray(cap) { -1 }
        for (i in oldVals.indices) {
            val v = oldVals[i]
            if (v == -1) continue
            val k = oldKeys[i]
            var slot = mix(k) and mask
            while (vals[slot] != -1) slot = (slot + 1) and mask
            keys[slot] = k
            vals[slot] = v
        }
    }

    private fun mix(x: Long): Int {
        var h = x xor (x ushr 33)
        h *= -0xae502812aa7333L
        h = h xor (h ushr 33)
        return h.toInt()
    }
}

private const val FIELD_UNKNOWN = 0
private const val FIELD_NODES = 1
private const val FIELD_EDGES = 2
private const val FIELD_ID = 3
private const val FIELD_LEVEL_ID = 4
private const val FIELD_KIND = 5
private const val FIELD_FROM = 6
private const val FIELD_TO = 7
private const val FIELD_CONNECTOR = 8
private const val FIELD_ASSET_ID = 9
private const val FIELD_CONNECTOR_ID = 10
private const val FIELD_STAIR_ASSEMBLY_ID = 11
private const val FIELD_UNIT_ID = 12
private const val FIELD_KEY = 13
private const val FIELD_START_BEARING_DEG = 14
private const val FIELD_END_BEARING_DEG = 15

private fun scanNodesArray(
    scanner: MiniJsonScanner,
    levelNames: MutableList<String>,
    nodes: PrimitiveNodeTable,
) {
    if (scanner.peekNonWs() != '[') {
        scanner.skipValue(0)
        return
    }
    scanner.readByte()
    val levelIntern = HashMap<String, Int>(16)
    val levelBytes = ArrayList<ByteArray>(16)
    var first = true
    while (true) {
        val ch = scanner.peekNonWs()
        if (ch == ']') {
            scanner.readByte()
            break
        }
        if (!first) scanner.expectChar(',')
        first = false
        if (scanner.peekNonWs() != '{') {
            scanner.skipValue(0)
            continue
        }
        scanner.readByte()
        var hasId = false
        var id = 0L
        var levelIdx = -1
        var isElevator = false
        var firstField = true
        while (true) {
            val fch = scanner.peekNonWs()
            if (fch == '}') {
                scanner.readByte()
                break
            }
            if (!firstField) scanner.expectChar(',')
            firstField = false
            val keyTag = scanner.readFieldKeyTag()
            scanner.expectChar(':')
            when (keyTag) {
                FIELD_ID -> {
                    val v = scanner.readLongOrNull()
                    if (v != null) {
                        id = v
                        hasId = true
                    }
                }
                FIELD_LEVEL_ID -> {
                    levelIdx = scanner.readInternedLevelIndex(levelNames, levelIntern, levelBytes)
                }
                FIELD_KIND -> {
                    isElevator = scanner.readStringEqualsAscii("elevator")
                }
                else -> scanner.skipValue(0)
            }
        }
        if (hasId && levelIdx >= 0) {
            nodes.put(id, levelIdx, isElevator)
        }
    }
}

private fun scanEdgesArray(
    scanner: MiniJsonScanner,
    out: MutableList<RawConnectorEdge>,
) {
    if (scanner.peekNonWs() != '[') {
        scanner.skipValue(0)
        return
    }
    scanner.readByte()
    var first = true
    while (true) {
        val ch = scanner.peekNonWs()
        if (ch == ']') {
            scanner.readByte()
            break
        }
        if (!first) scanner.expectChar(',')
        first = false
        if (scanner.peekNonWs() != '{') {
            scanner.skipValue(0)
            continue
        }
        scanner.readByte()
        var hasId = false
        var id = 0L
        var hasFrom = false
        var from = 0L
        var hasTo = false
        var to = 0L
        var connector: String? = null
        var assetId: String? = null
        var connectorId: String? = null
        var stairAssemblyId: String? = null
        var unitId: String? = null
        var edgeKey: String? = null
        var startBearing: Float? = null
        var endBearing: Float? = null
        var firstField = true
        while (true) {
            val fch = scanner.peekNonWs()
            if (fch == '}') {
                scanner.readByte()
                break
            }
            if (!firstField) scanner.expectChar(',')
            firstField = false
            val fieldTag = scanner.readFieldKeyTag()
            scanner.expectChar(':')
            when (fieldTag) {
                FIELD_ID -> {
                    val v = scanner.readLongOrNull()
                    if (v != null) {
                        id = v
                        hasId = true
                    }
                }
                FIELD_FROM -> {
                    val v = scanner.readLongOrNull()
                    if (v != null) {
                        from = v
                        hasFrom = true
                    }
                }
                FIELD_TO -> {
                    val v = scanner.readLongOrNull()
                    if (v != null) {
                        to = v
                        hasTo = true
                    }
                }
                FIELD_CONNECTOR -> connector = scanner.readConnectorKindOrNull()
                FIELD_ASSET_ID -> assetId = scanner.readStringOrNull()?.takeIf { it.isNotBlank() }
                FIELD_CONNECTOR_ID -> connectorId = scanner.readStringOrNull()?.takeIf { it.isNotBlank() }
                FIELD_STAIR_ASSEMBLY_ID -> stairAssemblyId = scanner.readStringOrNull()?.takeIf { it.isNotBlank() }
                FIELD_UNIT_ID -> unitId = scanner.readStringOrNull()?.takeIf { it.isNotBlank() }
                FIELD_KEY -> edgeKey = scanner.readStringOrNull()?.takeIf { it.isNotBlank() }
                FIELD_START_BEARING_DEG -> startBearing = scanner.readFiniteFloatOrNull()?.let(ConnectorViewsIndex::normalizeBearingDeg)
                FIELD_END_BEARING_DEG -> endBearing = scanner.readFiniteFloatOrNull()?.let(ConnectorViewsIndex::normalizeBearingDeg)
                else -> scanner.skipValue(0)
            }
        }
        if (hasId && hasFrom && hasTo && connector != null) {
            out += RawConnectorEdge(
                id = id,
                from = from,
                to = to,
                kind = connector,
                assetId = assetId,
                connectorId = connectorId,
                stairAssemblyId = stairAssemblyId,
                unitId = unitId,
                key = edgeKey,
                startBearingDeg = startBearing,
                endBearingDeg = endBearing,
            )
        }
    }
}

/**
 * Compact buffered UTF-8 streaming JSON scanner (RFC 8259) avoiding full-graph DOM allocation,
 * per-char synchronized reader calls, and transient string allocations while skipping numbers,
 * keys, and walking edges.
 */
private class MiniJsonScanner(private val stream: InputStream) {
    private val buf = ByteArray(16384)
    private var pos = 0
    private var limit = 0
    private var scratch = ByteArray(128)
    private val sb = StringBuilder(64)

    private fun fill(): Boolean {
        val n = stream.read(buf, 0, buf.size)
        if (n <= 0) {
            pos = 0
            limit = 0
            return false
        }
        pos = 0
        limit = n
        return true
    }

    private fun peekRaw(): Int {
        if (pos >= limit && !fill()) return -1
        return buf[pos].toInt() and 0xFF
    }

    fun readByte(): Int {
        if (pos >= limit && !fill()) throw IllegalArgumentException("Unexpected EOF")
        return buf[pos++].toInt() and 0xFF
    }

    fun peekNonWs(): Char {
        while (true) {
            val b = peekRaw()
            if (b == -1) throw IllegalArgumentException("Unexpected EOF")
            if (b > 0x20 || (b != 0x20 && b != 0x0A && b != 0x0D && b != 0x09)) {
                return b.toChar()
            }
            pos++
        }
    }

    fun expectChar(expected: Char) {
        val actual = peekNonWs()
        if (actual != expected) throw IllegalArgumentException("Expected '$expected', got '$actual'")
        pos++
    }

    private fun appendScratch(len: Int, b: Byte): Int {
        if (len >= MAX_JSON_STRING_BYTES) throw IllegalArgumentException("JSON string too large")
        if (len >= scratch.size) {
            scratch = scratch.copyOf(min(scratch.size * 2, MAX_JSON_STRING_BYTES))
        }
        scratch[len] = b
        return len + 1
    }

    /**
     * Reads a JSON string into [scratch] when unescaped, returning its byte length (`>= 0`),
     * or returns `-1` after populating [sb] when escapes were encountered.
     */
    private fun readStringIntoBuffers(): Int {
        expectChar('"')
        var len = 0
        while (true) {
            if (pos >= limit && !fill()) throw IllegalArgumentException("Unterminated string")
            val b = buf[pos++].toInt() and 0xFF
            if (b == '"'.code) return len
            if (b == '\\'.code) {
                sb.setLength(0)
                if (len > 0) sb.append(String(scratch, 0, len, Charsets.UTF_8))
                readEscapedTail()
                return -1
            }
            len = appendScratch(len, b.toByte())
        }
    }

    private fun readEscapedTail() {
        var utfLen = 0
        fun flushUtf() {
            if (utfLen > 0) {
                sb.append(String(scratch, 0, utfLen, Charsets.UTF_8))
                utfLen = 0
            }
        }
        appendEscapeChar()
        while (true) {
            val b = readByte()
            when (b) {
                '"'.code -> {
                    flushUtf()
                    return
                }
                '\\'.code -> {
                    flushUtf()
                    appendEscapeChar()
                }
                else -> {
                    if (b < 0x80 && utfLen == 0) {
                        if (sb.length >= MAX_JSON_STRING_BYTES) throw IllegalArgumentException("JSON string too large")
                        sb.append(b.toChar())
                    } else {
                        utfLen = appendScratch(utfLen, b.toByte())
                    }
                }
            }
        }
    }

    private fun appendEscapeChar() {
        when (val esc = readByte()) {
            '"'.code, '\\'.code, '/'.code -> sb.append(esc.toChar())
            'b'.code -> sb.append('\b')
            'f'.code -> sb.append('\u000C')
            'n'.code -> sb.append('\n')
            'r'.code -> sb.append('\r')
            't'.code -> sb.append('\t')
            'u'.code -> {
                var code = 0
                repeat(4) {
                    val d = Character.digit(readByte(), 16)
                    if (d < 0) throw IllegalArgumentException("Invalid unicode escape")
                    code = (code shl 4) or d
                }
                sb.append(code.toChar())
            }
            else -> throw IllegalArgumentException("Invalid escape")
        }
    }

    private fun scratchEqualsAscii(len: Int, lit: String): Boolean {
        if (len != lit.length) return false
        for (i in 0 until len) {
            if ((scratch[i].toInt() and 0xFF) != lit[i].code) return false
        }
        return true
    }

    fun readFieldKeyTag(): Int {
        val len = readStringIntoBuffers()
        if (len < 0) {
            return when (sb.toString()) {
                "nodes" -> FIELD_NODES
                "edges" -> FIELD_EDGES
                "id" -> FIELD_ID
                "level_id" -> FIELD_LEVEL_ID
                "kind" -> FIELD_KIND
                "from" -> FIELD_FROM
                "to" -> FIELD_TO
                "connector" -> FIELD_CONNECTOR
                "asset_id" -> FIELD_ASSET_ID
                "connector_id" -> FIELD_CONNECTOR_ID
                "stair_assembly_id" -> FIELD_STAIR_ASSEMBLY_ID
                "unit_id" -> FIELD_UNIT_ID
                "key" -> FIELD_KEY
                "start_bearing_deg" -> FIELD_START_BEARING_DEG
                "end_bearing_deg" -> FIELD_END_BEARING_DEG
                else -> FIELD_UNKNOWN
            }
        }
        return when (len) {
            2 -> when {
                scratchEqualsAscii(2, "id") -> FIELD_ID
                scratchEqualsAscii(2, "to") -> FIELD_TO
                else -> FIELD_UNKNOWN
            }
            3 -> if (scratchEqualsAscii(3, "key")) FIELD_KEY else FIELD_UNKNOWN
            4 -> when {
                scratchEqualsAscii(4, "from") -> FIELD_FROM
                scratchEqualsAscii(4, "kind") -> FIELD_KIND
                else -> FIELD_UNKNOWN
            }
            5 -> when {
                scratchEqualsAscii(5, "nodes") -> FIELD_NODES
                scratchEqualsAscii(5, "edges") -> FIELD_EDGES
                else -> FIELD_UNKNOWN
            }
            7 -> if (scratchEqualsAscii(7, "unit_id")) FIELD_UNIT_ID else FIELD_UNKNOWN
            8 -> when {
                scratchEqualsAscii(8, "level_id") -> FIELD_LEVEL_ID
                scratchEqualsAscii(8, "asset_id") -> FIELD_ASSET_ID
                else -> FIELD_UNKNOWN
            }
            9 -> if (scratchEqualsAscii(9, "connector")) FIELD_CONNECTOR else FIELD_UNKNOWN
            12 -> if (scratchEqualsAscii(12, "connector_id")) FIELD_CONNECTOR_ID else FIELD_UNKNOWN
            15 -> if (scratchEqualsAscii(15, "end_bearing_deg")) FIELD_END_BEARING_DEG else FIELD_UNKNOWN
            17 -> when {
                scratchEqualsAscii(17, "start_bearing_deg") -> FIELD_START_BEARING_DEG
                scratchEqualsAscii(17, "stair_assembly_id") -> FIELD_STAIR_ASSEMBLY_ID
                else -> FIELD_UNKNOWN
            }
            else -> FIELD_UNKNOWN
        }
    }

    fun readString(): String {
        val len = readStringIntoBuffers()
        return if (len >= 0) String(scratch, 0, len, Charsets.UTF_8) else sb.toString()
    }

    fun readStringEqualsAscii(target: String): Boolean {
        val ch = peekNonWs()
        if (ch != '"') {
            skipValue(0)
            return false
        }
        val len = readStringIntoBuffers()
        return if (len >= 0) scratchEqualsAscii(len, target) else sb.contentEquals(target)
    }

    fun readInternedLevelIndex(
        levelNames: MutableList<String>,
        levelIntern: MutableMap<String, Int>,
        levelBytes: MutableList<ByteArray>,
    ): Int {
        val ch = peekNonWs()
        if (ch != '"') {
            skipValue(0)
            return -1
        }
        val len = readStringIntoBuffers()
        if (len == 0) return -1
        if (len > 0) {
            for (i in 0 until levelBytes.size) {
                val cand = levelBytes[i]
                if (cand.size == len) {
                    var eq = true
                    for (j in 0 until len) {
                        if (cand[j] != scratch[j]) {
                            eq = false
                            break
                        }
                    }
                    if (eq) return i
                }
            }
            val s = String(scratch, 0, len, Charsets.UTF_8)
            if (s.isBlank()) return -1
            val existing = levelIntern[s]
            if (existing != null) return existing
            val idx = levelNames.size
            levelNames += s
            levelBytes += scratch.copyOf(len)
            levelIntern[s] = idx
            return idx
        }
        val s = sb.toString()
        if (s.isBlank()) return -1
        val existing = levelIntern[s]
        if (existing != null) return existing
        val idx = levelNames.size
        levelNames += s
        levelBytes += s.toByteArray(Charsets.UTF_8)
        levelIntern[s] = idx
        return idx
    }

    fun readConnectorKindOrNull(): String? {
        val ch = peekNonWs()
        if (ch != '"') {
            skipValue(0)
            return null
        }
        val len = readStringIntoBuffers()
        if (len >= 0) {
            return when (len) {
                4 -> if (scratchEqualsAscii(4, "ramp")) "ramp" else null
                6 -> if (scratchEqualsAscii(6, "stairs")) "stairs" else null
                8 -> if (scratchEqualsAscii(8, "elevator")) "elevator" else null
                9 -> if (scratchEqualsAscii(9, "escalator")) "escalator" else null
                else -> null
            }
        }
        val s = sb.toString()
        return s.takeIf { it in SUPPORTED_VIEW_KINDS }
    }

    fun readStringOrNull(): String? = when (peekNonWs()) {
        '"' -> readString()
        'n' -> {
            consumeLiteral("null")
            null
        }
        else -> {
            skipValue(0)
            null
        }
    }

    fun readLongOrNull(): Long? {
        val ch = peekNonWs()
        if (ch == 'n') {
            consumeLiteral("null")
            return null
        }
        if (ch != '-' && ch !in '0'..'9') {
            skipValue(0)
            return null
        }
        var negative = false
        if (ch == '-') {
            negative = true
            pos++
        }
        var digits = 0
        var acc = 0L
        var overflowOrFloat = false
        while (true) {
            val b = peekRaw()
            if (b in '0'.code..'9'.code) {
                pos++
                digits++
                if (!overflowOrFloat) {
                    val d = b - '0'.code
                    if (acc > (Long.MAX_VALUE - d) / 10L) {
                        overflowOrFloat = true
                    } else {
                        acc = acc * 10L + d
                    }
                }
            } else if (b == '.'.code || b == 'e'.code || b == 'E'.code || b == '+'.code || b == '-'.code) {
                overflowOrFloat = true
                pos++
            } else {
                break
            }
        }
        if (digits == 0 || overflowOrFloat) return null
        return if (negative) -acc else acc
    }

    fun readFiniteFloatOrNull(): Float? {
        val ch = peekNonWs()
        if (ch == 'n') {
            consumeLiteral("null")
            return null
        }
        if (ch != '-' && ch !in '0'..'9') {
            skipValue(0)
            return null
        }
        var len = 0
        while (true) {
            val b = peekRaw()
            if (b in '0'.code..'9'.code || b == '-'.code || b == '+'.code || b == '.'.code || b == 'e'.code || b == 'E'.code) {
                pos++
                len = appendScratch(len, b.toByte())
            } else {
                break
            }
        }
        if (len == 0) return null
        return String(scratch, 0, len, Charsets.US_ASCII).toDoubleOrNull()?.takeIf { it.isFinite() }?.toFloat()
    }

    private fun consumeLiteral(lit: String) {
        for (i in 0 until lit.length) {
            val actual = readByte()
            if (actual != lit[i].code) throw IllegalArgumentException("Expected '$lit'")
        }
    }

    private fun skipNumber() {
        var count = 0
        while (true) {
            val b = peekRaw()
            if (b in '0'.code..'9'.code || b == '-'.code || b == '+'.code || b == '.'.code || b == 'e'.code || b == 'E'.code) {
                pos++
                count++
            } else {
                break
            }
        }
        if (count == 0) throw IllegalArgumentException("Unexpected JSON token")
    }

    fun skipValue(depth: Int) {
        if (depth > MAX_JSON_DEPTH) throw IllegalArgumentException("JSON nesting too deep")
        when (peekNonWs()) {
            '"' -> skipString()
            '{' -> {
                pos++
                var first = true
                while (true) {
                    val c = peekNonWs()
                    if (c == '}') {
                        pos++
                        return
                    }
                    if (!first) expectChar(',')
                    first = false
                    skipString()
                    expectChar(':')
                    skipValue(depth + 1)
                }
            }
            '[' -> {
                pos++
                var first = true
                while (true) {
                    val c = peekNonWs()
                    if (c == ']') {
                        pos++
                        return
                    }
                    if (!first) expectChar(',')
                    first = false
                    skipValue(depth + 1)
                }
            }
            't' -> consumeLiteral("true")
            'f' -> consumeLiteral("false")
            'n' -> consumeLiteral("null")
            else -> skipNumber()
        }
    }

    private fun skipString() {
        expectChar('"')
        while (true) {
            if (pos >= limit && !fill()) throw IllegalArgumentException("Unterminated string")
            val b = buf[pos++].toInt() and 0xFF
            if (b == '"'.code) return
            if (b == '\\'.code) {
                val esc = readByte()
                if (esc == 'u'.code) repeat(4) { readByte() }
            }
        }
    }
}

/** One storey along an active vertical transition, distinguishing real stops from pass-through floors. */
data class ResolvedTransitionStop(
    val levelId: String,
    val shortName: String,
    val isStop: Boolean,
    val doorBearingDeg: Float? = null,
)

/**
 * Transition metadata resolved independently of whether the 3D cutaway PiP has rendered.
 * Honors explicit graph `door.exit` first, then authored/synthesized connector bearings, and keeps
 * real stops distinct from express pass-through storeys.
 */
data class ResolvedTransitionMetadata(
    val transition: TransitionState,
    val exitDoorSide: String?,
    val boardDoorDeg: Float?,
    val exitDoorDeg: Float?,
    val stops: List<ResolvedTransitionStop>,
) {
    val realStops: List<ResolvedTransitionStop> get() = stops.filter { it.isStop }
    val passThroughStops: List<ResolvedTransitionStop> get() = stops.filter { !it.isStop }
}

/**
 * Resolves the relative exit door side ("front" | "rear" | "left" | "right") from
 * explicit graph `door.exit` first, then authored `(boardDoorDeg, exitDoorDeg)` compass bearings.
 */
fun resolveCabExitSide(
    doorExit: String?,
    boardDoorDeg: Float?,
    exitDoorDeg: Float?,
): String? {
    if (!doorExit.isNullOrBlank()) return doorExit
    if (boardDoorDeg == null || exitDoorDeg == null) return null
    val delta = ((exitDoorDeg - boardDoorDeg) % 360f + 360f) % 360f
    return when {
        delta < 45f || delta >= 315f -> "front"
        delta in 135f..225f -> "rear"
        delta in 45f..135f -> "right"
        else -> "left"
    }
}

/**
 * Resolves door-exit guidance and real-stop vs pass-through metadata for [transition] using
 * [station] and [connectorViews], matching `knz-scene`'s transition planner and `map.set_pip`
 * without ever enabling the GPU PiP pass.
 */
fun resolveTransitionMetadata(
    transition: TransitionState,
    station: PackageInfo?,
    connectorViews: ConnectorViewsIndex,
): ResolvedTransitionMetadata {
    val anchorElevM = connectorViews.anchorElevM
    val levelById = station?.levels?.associateBy { it.levelId }.orEmpty()
    val canonicalByLevelId = HashMap<String, String>()
    if (station != null) {
        for (floor in station.floors) {
            canonicalByLevelId[floor.canonicalLevelId] = floor.canonicalLevelId
            for (member in floor.levelIds) {
                canonicalByLevelId[member] = floor.canonicalLevelId
            }
        }
    }
    val canonicalOf: (String) -> String = { id -> canonicalByLevelId[id] ?: id }

    fun levelY(levelId: String, candidateView: ConnectorViewEntry?): Float? =
        levelById[levelId]?.let { (it.zM - anchorElevM).toFloat() }
            ?: station?.floors?.firstOrNull { levelId in it.levelIds || it.canonicalLevelId == levelId }
                ?.let { (it.zM - anchorElevM).toFloat() }
            ?: candidateView?.stops?.firstOrNull { it.levelId == levelId || canonicalOf(it.levelId) == canonicalOf(levelId) }?.yM

    fun stopInView(v: ConnectorViewEntry, levelId: String, yM: Float?): ConnectorViewStop? =
        v.stopFor(levelId, yM) ?: v.stopFor(canonicalOf(levelId), yM)

    val rawAssetId = transition.assetId?.takeIf { it.isNotBlank() }
    val kindFilter = transition.kind.takeIf { it in SUPPORTED_VIEW_KINDS }
    fun byEdgeKey(key: String): ConnectorViewEntry? =
        connectorViews.byEdgeKey[key]?.takeIf { kindFilter == null || it.kind == kindFilter }

    // Rust `ConnectorViews::resolve` precedence (connector_views.rs:592-613):
    // 1. byAssetId (first-wins canonical asset_id + secondary aliases),
    // 2. byEdgeKey over the ride's graph edge keys (first-wins, filtered by connector kind),
    // 3. byLevelPair ONLY when transition carries no concrete asset identity (`rawAssetId == null`),
    //    never borrowing an adjacent sibling elevator's door side or stops when an assetId is known.
    val directView = rawAssetId?.let { connectorViews.byAssetId[it] }
        ?: transition.edgeKeys.firstNotNullOfOrNull(::byEdgeKey)
        ?: rawAssetId?.let(::byEdgeKey)
    var view: ConnectorViewEntry? = directView
    var ambiguousBearings = false

    if (view == null && rawAssetId == null) {
        val pairMatches = connectorViews.byLevelPairMatches(
            levelA = transition.from.levelId,
            levelB = transition.to.levelId,
            kind = kindFilter,
            canonicalOf = canonicalOf,
        )
        if (pairMatches.size == 1) {
            view = pairMatches[0]
        } else if (pairMatches.size > 1) {
            val sides = pairMatches.mapNotNull { cand ->
                val fy = levelY(transition.from.levelId, cand)
                val ty = levelY(transition.to.levelId, cand)
                val b = stopInView(cand, transition.from.levelId, fy)?.doorBearingDeg
                val e = stopInView(cand, transition.to.levelId, ty)?.doorBearingDeg
                resolveCabExitSide(doorExit = null, boardDoorDeg = b, exitDoorDeg = e)
            }.distinct()
            val stopSets = pairMatches.map { cand ->
                cand.stops.map { canonicalOf(it.levelId) }.toSet()
            }.distinct()
            if (sides.size > 1 || stopSets.size > 1) {
                // Conflicting bearings or stop patterns across multiple anonymous connectors on the
                // same level pair: do not guess an ambiguous door-side hint or stop list.
                ambiguousBearings = true
            } else {
                view = pairMatches.first()
            }
        }
    }

    val fromY = levelY(transition.from.levelId, view)
    val toY = levelY(transition.to.levelId, view)
    val boardDoorDeg = if (ambiguousBearings) null else view?.let { stopInView(it, transition.from.levelId, fromY)?.doorBearingDeg }
    val exitDoorDeg = if (ambiguousBearings) null else view?.let { stopInView(it, transition.to.levelId, toY)?.doorBearingDeg }
    val exitDoorSide = resolveCabExitSide(
        doorExit = transition.door?.exit,
        boardDoorDeg = boardDoorDeg,
        exitDoorDeg = exitDoorDeg,
    )

    val stops = resolveTransitionStops(
        transition = transition,
        station = station,
        view = view,
        anchorElevM = anchorElevM,
        fromY = fromY,
        toY = toY,
        boardDoorDeg = boardDoorDeg,
        exitDoorDeg = exitDoorDeg,
    )

    return ResolvedTransitionMetadata(
        transition = transition,
        exitDoorSide = exitDoorSide,
        boardDoorDeg = boardDoorDeg,
        exitDoorDeg = exitDoorDeg,
        stops = stops,
    )
}

private fun resolveTransitionStops(
    transition: TransitionState,
    station: PackageInfo?,
    view: ConnectorViewEntry?,
    anchorElevM: Double,
    fromY: Float?,
    toY: Float?,
    boardDoorDeg: Float?,
    exitDoorDeg: Float?,
): List<ResolvedTransitionStop> {
    val wantsStops = transition.kind == "elevator" ||
        transition.stops.isNotEmpty() ||
        view?.stops?.isNotEmpty() == true
    if (!wantsStops) return emptyList()

    if (fromY == null || toY == null || (station == null && view == null)) {
        return transition.stops.map { stop ->
            ResolvedTransitionStop(levelId = stop, shortName = stop, isStop = true)
        }
    }

    val lowerY = min(fromY, toY)
    val upperY = max(fromY, toY)
    val goingUp = fromY <= toY
    val loRef = if (goingUp) transition.from else transition.to
    val hiRef = if (goingUp) transition.to else transition.from
    val loDoor = if (goingUp) boardDoorDeg else exitDoorDeg
    val hiDoor = if (goingUp) exitDoorDeg else boardDoorDeg

    val levelById = station?.levels?.associateBy { it.levelId }.orEmpty()
    val preferredBuilding = levelById[transition.from.levelId]?.buildingId
        ?: levelById[transition.to.levelId]?.buildingId
    val routeStopNames = transition.stops.toSet()

    data class Intermediate(
        val levelId: String,
        val shortName: String,
        val ordinal: Int,
        val yM: Float,
        val isStop: Boolean,
        val doorBearingDeg: Float?,
    )

    val intermediates = mutableListOf<Intermediate>()
    val visitedY = mutableListOf<Float>()

    val floors = station?.floors.orEmpty()
    for ((idx, floor) in floors.withIndex()) {
        val floorY = (floor.zM - anchorElevM).toFloat()
        if (floorY <= lowerY + CONNECTOR_LEVEL_EPS_M || floorY >= upperY - CONNECTOR_LEVEL_EPS_M) continue
        if (visitedY.any { abs(it - floorY) <= CONNECTOR_LEVEL_EPS_M }) continue
        visitedY += floorY

        var bestIdx = idx
        var bestScore = -1
        for ((candIdx, cand) in floors.withIndex()) {
            val candY = (cand.zM - anchorElevM).toFloat()
            if (abs(candY - floorY) > CONNECTOR_LEVEL_EPS_M) continue
            val candInfo = levelById[cand.canonicalLevelId]
            val viewMatch = view != null && view.stops.any { s ->
                s.levelId in cand.levelIds || s.levelId == cand.canonicalLevelId
            }
            val levelIdMatch = cand.canonicalLevelId in routeStopNames || cand.levelIds.any { it in routeStopNames }
            val shortNameMatch = cand.shortName in routeStopNames
            val buildingMatch = preferredBuilding != null && candInfo?.buildingId == preferredBuilding
            // Composite priority matching Rust `transition.rs:645-666` while allowing preferredBuilding
            // to break ties when multiple buildings share the same elevation and shortName.
            val score = (if (viewMatch) 8 else 0) +
                (if (levelIdMatch) 4 else 0) +
                (if (shortNameMatch) 2 else 0) +
                (if (buildingMatch) 1 else 0)
            if (score > bestScore) {
                bestScore = score
                bestIdx = candIdx
            }
        }

        val chosen = floors[bestIdx]
        val chosenY = (chosen.zM - anchorElevM).toFloat()
        val chosenInfo = levelById[chosen.canonicalLevelId]
        val matchedStop = view?.let { v ->
            v.stops.firstOrNull { s -> s.levelId in chosen.levelIds || s.levelId == chosen.canonicalLevelId }
                ?: v.stops.firstOrNull { s -> abs(s.yM - chosenY) <= CONNECTOR_LEVEL_EPS_M }
        }
        val stopInRoute = (chosen.shortName in routeStopNames || chosen.levelIds.any { it in routeStopNames }) &&
            chosen.canonicalLevelId != transition.from.levelId &&
            chosen.canonicalLevelId != transition.to.levelId &&
            chosen.shortName != transition.from.shortName &&
            chosen.shortName != transition.to.shortName

        val isStop = if (transition.kind == "elevator") {
            if (view != null && view.stops.isNotEmpty()) {
                matchedStop != null
            } else {
                stopInRoute
            }
        } else {
            stopInRoute
        }

        intermediates += Intermediate(
            levelId = matchedStop?.levelId ?: chosen.canonicalLevelId,
            shortName = chosen.shortName,
            ordinal = chosenInfo?.ordinal ?: matchedStop?.ordinal ?: 0,
            yM = chosenY,
            isStop = isStop,
            doorBearingDeg = matchedStop?.doorBearingDeg,
        )
    }

    if (view != null) {
        for (stop in view.stops) {
            if (stop.yM <= lowerY + CONNECTOR_LEVEL_EPS_M || stop.yM >= upperY - CONNECTOR_LEVEL_EPS_M) continue
            if (intermediates.any { abs(it.yM - stop.yM) <= CONNECTOR_LEVEL_EPS_M }) continue
            val shortName = levelById[stop.levelId]?.shortName
                ?: station?.floors?.firstOrNull { stop.levelId in it.levelIds || it.canonicalLevelId == stop.levelId }?.shortName
                ?: stop.ordinal.toString()
            intermediates += Intermediate(
                levelId = stop.levelId,
                shortName = shortName,
                ordinal = stop.ordinal,
                yM = stop.yM,
                isStop = true,
                doorBearingDeg = stop.doorBearingDeg,
            )
        }
    }

    intermediates.sortWith(compareBy<Intermediate> { it.yM }.thenBy { it.ordinal })

    return buildList(intermediates.size + 2) {
        add(
            ResolvedTransitionStop(
                levelId = loRef.levelId,
                shortName = loRef.shortName,
                isStop = true,
                doorBearingDeg = loDoor,
            ),
        )
        for (ring in intermediates) {
            add(
                ResolvedTransitionStop(
                    levelId = ring.levelId,
                    shortName = ring.shortName,
                    isStop = ring.isStop,
                    doorBearingDeg = ring.doorBearingDeg,
                ),
            )
        }
        if (hiRef.levelId != loRef.levelId || hiRef.shortName != loRef.shortName) {
            add(
                ResolvedTransitionStop(
                    levelId = hiRef.levelId,
                    shortName = hiRef.shortName,
                    isStop = true,
                    doorBearingDeg = hiDoor,
                ),
            )
        }
    }
}

internal object TransitionStopStrings {
    fun passThroughChip(shortName: String): L10n = L10n(
        ja = "${shortName}（通過）",
        en = "$shortName (no stop)",
        zhHant = "${shortName}（不停靠）",
        zhHans = "${shortName}（不停靠）",
        ko = "$shortName (통과)",
    )

    fun passesSummary(floors: String): L10n = L10n(
        ja = "通過: $floors",
        en = "Passes $floors",
        zhHant = "不停靠：$floors",
        zhHans = "不停靠：$floors",
        ko = "통과: $floors",
    )
}

/**
 * Formats resolved stops for merged semantics / accessibility summaries, keeping real stops
 * distinct from express pass-through storeys in every supported locale.
 */
internal fun resolvedStopsSummaryText(stops: List<ResolvedTransitionStop>, lang: Lang): String? {
    if (stops.isEmpty()) return null
    val real = stops.filter { it.isStop }.map { it.shortName }
    val passThrough = stops.filter { !it.isStop }.map { it.shortName }
    val realPart = real.joinToString(" ")
    if (passThrough.isEmpty()) return realPart.takeIf { it.isNotBlank() }
    val passPart = TransitionStopStrings.passesSummary(passThrough.joinToString(" ")).get(lang)
    return if (realPart.isNotBlank()) "$realPart · $passPart" else passPart
}
