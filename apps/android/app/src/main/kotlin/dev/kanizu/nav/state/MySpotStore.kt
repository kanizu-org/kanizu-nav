package dev.kanizu.nav.state

import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.Poi
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.UUID
import kotlin.math.abs
import kotlin.math.hypot

/** Hard per-station quota for device-local My Spots (PR-F11). */
const val MAX_SPOTS_PER_STATION = 10

/** Hard character cap (Unicode code points) for a saved spot's name. */
const val MAX_SPOT_NAME_LEN = 40

private const val POINT_MATCH_EPSILON_M = 0.5

/**
 * 5-language copy for My Spots UI on Android (verbatim parity with `i18n/strings.json`
 * without editing the shared string table, keeping zero conflict with PR-F9).
 */
object MySpotStrings {
    val mySpots = L10n(
        ja = "マイスポット",
        en = "My Spots",
        zhHant = "我的收藏",
        zhHans = "我的收藏",
        ko = "내 장소",
    )
    val mySpotsEmpty = L10n(
        ja = "☆ をタップすると、よく使う場所をここに保存できます。",
        en = "Tap ☆ on any place to keep it here.",
        zhHant = "點按任一地點的 ☆，即可收藏常用地點。",
        zhHans = "点击任意地点的 ☆，即可将常用地点收藏在这里。",
        ko = "장소에서 ☆를 누르면 자주 가는 곳을 여기에 저장할 수 있습니다.",
    )
    val save = L10n(
        ja = "保存",
        en = "Save",
        zhHant = "收藏",
        zhHans = "收藏",
        ko = "저장",
    )
    val saved = L10n(
        ja = "保存済み",
        en = "Saved",
        zhHant = "已收藏",
        zhHans = "已收藏",
        ko = "저장됨",
    )
    val savedToast = L10n(
        ja = "マイスポットに保存しました",
        en = "Saved to My Spots",
        zhHant = "已加入我的收藏",
        zhHans = "已加入我的收藏",
        ko = "내 장소에 저장되었습니다",
    )
    val removedToast = L10n(
        ja = "マイスポットから削除しました",
        en = "Removed from My Spots",
        zhHant = "已從我的收藏移除",
        zhHans = "已从我的收藏移除",
        ko = "내 장소에서 삭제되었습니다",
    )
    val rename = L10n(
        ja = "名前を変更",
        en = "Rename",
        zhHant = "重新命名",
        zhHans = "重命名",
        ko = "이름 변경",
    )
    val renamePlaceholder = L10n(
        ja = "別名を入力（例：待ち合わせ場所）",
        en = "Custom label (e.g. Meeting spot)",
        zhHant = "輸入自訂名稱（例如：會合地點）",
        zhHans = "输入自定义名称（例如：会合地点）",
        ko = "별칭 입력 (예: 만나는 장소)",
    )
    val remove = L10n(
        ja = "削除",
        en = "Remove",
        zhHant = "移除",
        zhHans = "删除",
        ko = "삭제",
    )
    val renamedToast = L10n(
        ja = "マイスポットの名前を更新しました",
        en = "Spot label updated",
        zhHant = "已更新收藏名稱",
        zhHans = "已更新收藏名称",
        ko = "내 장소 이름이 변경되었습니다",
    )
    val mapPoint = L10n(
        ja = "マップで選択した地点",
        en = "Pinned map spot",
        zhHant = "地圖標記地點",
        zhHans = "地图标记地点",
        ko = "지도에서 선택한 지점",
    )
    val limitReached = L10n(
        ja = "マイスポットは1駅あたり最大10件まで保存できます",
        en = "You can save up to 10 My Spots per station",
        zhHant = "每個車站最多可收藏 10 個我的收藏",
        zhHans = "每个车站最多可收藏 10 个我的收藏",
        ko = "역당 최대 10개의 내 장소를 저장할 수 있습니다",
    )
}

/** A device-local saved place scoped to one station (`filesDir/my_spots.json`). */
@Serializable
data class MySpot(
    val id: String,
    val stationId: String,
    val poiId: String? = null,
    val levelId: String,
    val eastM: Double,
    val northM: Double,
    val upM: Double = 0.0,
    val name: String,
    val createdAtMs: Long,
)

/** Outcome of saving or toggling a spot in [MySpotStore]. */
sealed interface SaveSpotResult {
    data class Saved(val spot: MySpot) : SaveSpotResult
    data class Updated(val spot: MySpot) : SaveSpotResult
    data class Removed(val spot: MySpot) : SaveSpotResult
    data class LimitReached(val limit: Int = MAX_SPOTS_PER_STATION) : SaveSpotResult
}

/**
 * A [MySpot] resolved against the currently loaded station package.
 * When a saved `poiId` disappears after a package refresh, [poi] is null and the spot
 * degrades gracefully to a coordinate map point on [resolvedLevelId] using `(eastM, northM, upM)`.
 */
data class ResolvedMySpot(
    val spot: MySpot,
    val poi: Poi?,
    val resolvedLevelId: String,
    val floorShortName: String?,
    val eastM: Double,
    val northM: Double,
    val upM: Double,
) {
    val isStalePoiFallback: Boolean get() = spot.poiId != null && poi == null

    fun toPickedPoint(): PickedPoint = PickedPoint(
        x = eastM,
        y = northM,
        levelId = resolvedLevelId,
        floorShortName = floorShortName,
        label = spot.name,
        savedSpotId = spot.id,
    )

    fun toRouteEndpoint(): RouteEndpoint =
        if (poi != null) RouteEndpoint.Place(poi) else RouteEndpoint.Picked(toPickedPoint())
}

/** Persistence abstraction so [MySpotStore] writes to `filesDir/my_spots.json` in production and memory in tests. */
interface MySpotPersistence {
    fun load(): String?
    fun save(json: String)
}

/** App-private JSON file persistence (`context.filesDir/my_spots.json`). */
class FileMySpotPersistence(private val file: File) : MySpotPersistence {
    override fun load(): String? = runCatching {
        if (file.isFile) file.readText(Charsets.UTF_8) else null
    }.getOrNull()

    override fun save(json: String) {
        runCatching {
            file.parentFile?.mkdirs()
            val tmp = File(file.parentFile, "${file.name}.tmp")
            tmp.writeText(json, Charsets.UTF_8)
            try {
                Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING, StandardCopyOption.ATOMIC_MOVE)
            } catch (_: Throwable) {
                Files.move(tmp.toPath(), file.toPath(), StandardCopyOption.REPLACE_EXISTING)
            }
        }
    }
}

/** Pure JVM in-memory persistence for unit tests. */
class InMemoryMySpotPersistence(private var content: String? = null) : MySpotPersistence {
    val rawJson: String? get() = content

    override fun load(): String? = content

    override fun save(json: String) {
        content = json
    }
}

/** Trims whitespace and caps at [MAX_SPOT_NAME_LEN] Unicode code points without splitting surrogate pairs. */
fun sanitizeSpotName(raw: String): String {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return ""
    var count = 0
    var offset = 0
    while (offset < trimmed.length && count < MAX_SPOT_NAME_LEN) {
        val cp = trimmed.codePointAt(offset)
        offset += Character.charCount(cp)
        count++
    }
    return trimmed.substring(0, offset)
}

/**
 * Device-local saved places store (no account, no external deps, < 10 KB on disk).
 * Enforces the 10-spot-per-station cap and 40-character name cap on every mutation.
 */
class MySpotStore(
    private val persistence: MySpotPersistence,
    private val now: () -> Long = System::currentTimeMillis,
    private val idGenerator: () -> String = { UUID.randomUUID().toString() },
) {
    private var spots: List<MySpot> = loadInitial()

    private fun loadInitial(): List<MySpot> {
        val raw = persistence.load() ?: return emptyList()
        val decoded = runCatching { KnzJson.decodeFromString<List<MySpot>>(raw) }.getOrNull() ?: return emptyList()
        val seenIds = HashSet<String>()
        val perStation = HashMap<String, Int>()
        val out = ArrayList<MySpot>(decoded.size)
        for (item in decoded) {
            if (item.id.isBlank() || item.stationId.isBlank()) continue
            if (!item.eastM.isFinite() || !item.northM.isFinite() || !item.upM.isFinite()) continue
            if (!seenIds.add(item.id)) continue
            val count = perStation[item.stationId] ?: 0
            if (count >= MAX_SPOTS_PER_STATION) continue
            perStation[item.stationId] = count + 1
            out.add(item.copy(name = sanitizeSpotName(item.name).ifEmpty { item.levelId.ifBlank { "Spot" } }))
        }
        return out
    }

    private fun persist() {
        persistence.save(KnzJson.encodeToString(spots))
    }

    fun all(): List<MySpot> = spots

    fun list(stationId: String): List<MySpot> = spots.filter { it.stationId == stationId }

    fun findById(id: String): MySpot? = spots.firstOrNull { it.id == id }

    fun findByPoi(stationId: String, poiId: String): MySpot? =
        spots.firstOrNull { it.stationId == stationId && it.poiId == poiId }

    fun findByPoint(stationId: String, levelId: String, eastM: Double, northM: Double): MySpot? =
        spots.firstOrNull {
            it.stationId == stationId &&
                it.poiId == null &&
                it.levelId == levelId &&
                hypot(it.eastM - eastM, it.northM - northM) < POINT_MATCH_EPSILON_M
        }

    /**
     * Saves a new spot or updates an existing spot matching `(stationId, poiId)`.
     * Returns [SaveSpotResult.LimitReached] without dropping any existing spot if the station already has 10 spots.
     */
    fun saveOrUpdate(
        stationId: String,
        poiId: String?,
        levelId: String,
        eastM: Double,
        northM: Double,
        upM: Double,
        name: String,
    ): SaveSpotResult {
        val cleanName = sanitizeSpotName(name).ifEmpty { levelId.ifBlank { "Spot" } }
        if (poiId != null) {
            val idx = spots.indexOfFirst { it.stationId == stationId && it.poiId == poiId }
            if (idx >= 0) {
                val updated = spots[idx].copy(
                    levelId = levelId,
                    eastM = eastM,
                    northM = northM,
                    upM = upM,
                    name = cleanName,
                )
                spots = spots.toMutableList().apply { set(idx, updated) }
                persist()
                return SaveSpotResult.Updated(updated)
            }
        }
        if (spots.count { it.stationId == stationId } >= MAX_SPOTS_PER_STATION) {
            return SaveSpotResult.LimitReached(MAX_SPOTS_PER_STATION)
        }
        val created = MySpot(
            id = idGenerator(),
            stationId = stationId,
            poiId = poiId,
            levelId = levelId,
            eastM = eastM,
            northM = northM,
            upM = upM,
            name = cleanName,
            createdAtMs = now(),
        )
        spots = listOf(created) + spots
        persist()
        return SaveSpotResult.Saved(created)
    }

    /** Toggles a POI in My Spots: removes if already saved, otherwise saves (subject to 10-spot limit). */
    fun togglePoi(
        stationId: String,
        poiId: String,
        levelId: String,
        eastM: Double,
        northM: Double,
        upM: Double,
        name: String,
    ): SaveSpotResult {
        val existing = findByPoi(stationId, poiId)
        if (existing != null) {
            remove(existing.id)
            return SaveSpotResult.Removed(existing)
        }
        return saveOrUpdate(stationId, poiId, levelId, eastM, northM, upM, name)
    }

    /** Toggles a dropped map point in My Spots: removes if matched by id or coordinate, otherwise saves. */
    fun togglePoint(
        stationId: String,
        levelId: String,
        eastM: Double,
        northM: Double,
        upM: Double,
        name: String,
        savedSpotId: String? = null,
    ): SaveSpotResult {
        val existing = savedSpotId?.let { findById(it) } ?: findByPoint(stationId, levelId, eastM, northM)
        if (existing != null) {
            remove(existing.id)
            return SaveSpotResult.Removed(existing)
        }
        return saveOrUpdate(stationId, null, levelId, eastM, northM, upM, name)
    }

    /** Renames a saved spot, trimming and capping at 40 characters. Blank names keep the existing name. */
    fun rename(id: String, newName: String): MySpot? {
        val idx = spots.indexOfFirst { it.id == id }
        if (idx < 0) return null
        val clean = sanitizeSpotName(newName)
        if (clean.isEmpty()) return spots[idx]
        val updated = spots[idx].copy(name = clean)
        spots = spots.toMutableList().apply { set(idx, updated) }
        persist()
        return updated
    }

    /** Removes a saved spot by id, returning the removed record if present. */
    fun remove(id: String): MySpot? {
        val idx = spots.indexOfFirst { it.id == id }
        if (idx < 0) return null
        val removed = spots[idx]
        spots = spots.filterNot { it.id == id }
        persist()
        return removed
    }

    /**
     * Resolves a saved spot against the loaded [station] and [pois].
     * If `spot.poiId` no longer exists, degrades cleanly to a coordinate point on the matching
     * `levelId` or the floor with the closest elevation `zM` to `spot.upM`.
     */
    fun resolve(spot: MySpot, station: PackageInfo, pois: List<Poi>): ResolvedMySpot {
        val poi = spot.poiId?.let { pid -> pois.firstOrNull { it.poiId == pid } }
        if (poi != null) {
            val level = station.levels.firstOrNull { it.levelId == poi.levelId }
            val short = level?.shortName?.takeIf { it.isNotBlank() }
                ?: station.floors.firstOrNull { poi.levelId in it.levelIds || it.canonicalLevelId == poi.levelId }?.shortName?.takeIf { it.isNotBlank() }
            val east = poi.xyz.getOrNull(0)?.takeIf { it.isFinite() } ?: spot.eastM
            val north = poi.xyz.getOrNull(1)?.takeIf { it.isFinite() } ?: spot.northM
            val up = poi.xyz.getOrNull(2)?.takeIf { it.isFinite() } ?: level?.zM ?: spot.upM
            return ResolvedMySpot(
                spot = spot,
                poi = poi,
                resolvedLevelId = poi.levelId.ifBlank { spot.levelId },
                floorShortName = short,
                eastM = east,
                northM = north,
                upM = up,
            )
        }
        val (levelId, floorShort) = resolveLevel(spot, station)
        return ResolvedMySpot(
            spot = spot,
            poi = null,
            resolvedLevelId = levelId,
            floorShortName = floorShort,
            eastM = spot.eastM,
            northM = spot.northM,
            upM = spot.upM,
        )
    }

    fun resolveAll(station: PackageInfo?, pois: List<Poi>): List<ResolvedMySpot> {
        if (station == null || station.stationId.isBlank()) return emptyList()
        return list(station.stationId).map { resolve(it, station, pois) }
    }

    private fun resolveLevel(spot: MySpot, station: PackageInfo): Pair<String, String?> {
        val exactLevel = station.levels.firstOrNull { it.levelId == spot.levelId }
        if (exactLevel != null) {
            val short = exactLevel.shortName.takeIf { it.isNotBlank() }
                ?: station.floors.firstOrNull { exactLevel.levelId in it.levelIds || it.canonicalLevelId == exactLevel.levelId }?.shortName?.takeIf { it.isNotBlank() }
            return exactLevel.levelId to short
        }
        val matchingFloor = station.floors.firstOrNull { spot.levelId in it.levelIds || it.canonicalLevelId == spot.levelId }
        if (matchingFloor != null) {
            return matchingFloor.canonicalLevelId to matchingFloor.shortName.takeIf { it.isNotBlank() }
        }
        val nearestFloor = station.floors.minByOrNull { abs(it.zM - spot.upM) }
        if (nearestFloor != null) {
            return nearestFloor.canonicalLevelId to nearestFloor.shortName.takeIf { it.isNotBlank() }
        }
        val nearestLevel = station.levels.minByOrNull { abs(it.zM - spot.upM) }
        if (nearestLevel != null) {
            return nearestLevel.levelId to nearestLevel.shortName.takeIf { it.isNotBlank() }
        }
        return spot.levelId to null
    }
}
