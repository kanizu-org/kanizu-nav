import Foundation

/// Hard per-station quota for device-local My Spots (PR-F11).
let maxSpotsPerStation = 10

/// Hard character cap for a saved spot's name.
let maxSpotNameLen = 40

private let pointMatchEpsilonM = 0.5

/// 5-language copy for My Spots UI on iOS (verbatim parity with `i18n/strings.json`
/// without editing the shared string table, keeping zero conflict with PR-F9).
enum MySpotStrings {
    static let mySpots = L10n(
        "マイスポット",
        "My Spots",
        zhHant: "我的收藏",
        zhHans: "我的收藏",
        ko: "내 장소"
    )
    static let mySpotsEmpty = L10n(
        "☆ をタップすると、よく使う場所をここに保存できます。",
        "Tap ☆ on any place to keep it here.",
        zhHant: "點按任一地點的 ☆，即可收藏常用地點。",
        zhHans: "点击任意地点的 ☆，即可将常用地点收藏在这里。",
        ko: "장소에서 ☆를 누르면 자주 가는 곳을 여기에 저장할 수 있습니다."
    )
    static let save = L10n(
        "保存",
        "Save",
        zhHant: "收藏",
        zhHans: "收藏",
        ko: "저장"
    )
    static let saved = L10n(
        "保存済み",
        "Saved",
        zhHant: "已收藏",
        zhHans: "已收藏",
        ko: "저장됨"
    )
    static let savedToast = L10n(
        "マイスポットに保存しました",
        "Saved to My Spots",
        zhHant: "已加入我的收藏",
        zhHans: "已加入我的收藏",
        ko: "내 장소에 저장되었습니다"
    )
    static let removedToast = L10n(
        "マイスポットから削除しました",
        "Removed from My Spots",
        zhHant: "已從我的收藏移除",
        zhHans: "已从我的收藏移除",
        ko: "내 장소에서 삭제되었습니다"
    )
    static let rename = L10n(
        "名前を変更",
        "Rename",
        zhHant: "重新命名",
        zhHans: "重命名",
        ko: "이름 변경"
    )
    static let renamePlaceholder = L10n(
        "別名を入力（例：待ち合わせ場所）",
        "Custom label (e.g. Meeting spot)",
        zhHant: "輸入自訂名稱（例如：會合地點）",
        zhHans: "输入自定义名称（例如：会合地点）",
        ko: "별칭 입력 (예: 만나는 장소)"
    )
    static let remove = L10n(
        "削除",
        "Remove",
        zhHant: "移除",
        zhHans: "删除",
        ko: "삭제"
    )
    static let renamedToast = L10n(
        "マイスポットの名前を更新しました",
        "Spot label updated",
        zhHant: "已更新收藏名稱",
        zhHans: "已更新收藏名称",
        ko: "내 장소 이름이 변경되었습니다"
    )
    static let mapPoint = L10n(
        "マップで選択した地点",
        "Pinned map spot",
        zhHant: "地圖標記地點",
        zhHans: "地图标记地点",
        ko: "지도에서 선택한 지점"
    )
    static let limitReached = L10n(
        "マイスポットは1駅あたり最大10件まで保存できます",
        "You can save up to 10 My Spots per station",
        zhHant: "每個車站最多可收藏 10 個我的收藏",
        zhHans: "每个车站最多可收藏 10 个我的收藏",
        ko: "역당 최대 10개의 내 장소를 저장할 수 있습니다"
    )
}

/// A device-local saved place scoped to one station (`Application Support/my_spots.json`).
struct MySpot: Codable, Equatable, Hashable, Identifiable {
    var id: String
    var stationId: String
    var poiId: String?
    var levelId: String
    var eastM: Double
    var northM: Double
    var upM: Double
    var name: String
    var createdAtMs: Int64
}

/// Outcome of saving or toggling a spot in `MySpotStore`.
enum SaveSpotResult: Equatable {
    case saved(MySpot)
    case updated(MySpot)
    case removed(MySpot)
    case limitReached(limit: Int)
}

/// A `MySpot` resolved against the currently loaded station package.
/// When a saved `poiId` disappears after a package refresh, `poi` is nil and the spot
/// degrades gracefully to a coordinate map point on `resolvedLevelId` using `(eastM, northM, upM)`.
struct ResolvedMySpot: Equatable, Identifiable {
    var spot: MySpot
    var poi: Poi?
    var resolvedLevelId: String
    var floorShortName: String?
    var eastM: Double
    var northM: Double
    var upM: Double

    var id: String { spot.id }
    var isStalePoiFallback: Bool { spot.poiId != nil && poi == nil }

    func toPickedPoint() -> PickedPoint {
        PickedPoint(
            x: eastM,
            y: northM,
            levelId: resolvedLevelId,
            floorShortName: floorShortName,
            label: spot.name,
            savedSpotId: spot.id
        )
    }

    func toRouteEndpoint() -> RouteEndpoint {
        if let poi {
            return .place(poi)
        }
        return .picked(toPickedPoint())
    }
}

/// Persistence abstraction so `MySpotStore` writes to Application Support in production and memory in tests.
protocol MySpotPersistence: AnyObject {
    func load() -> Data?
    func save(_ data: Data)
}

/// JSON file persistence under Application Support (creating the directory if needed).
final class FileMySpotPersistence: MySpotPersistence {
    let fileURL: URL

    init(fileURL: URL? = nil) {
        if let fileURL {
            self.fileURL = fileURL
        } else {
            let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
                ?? FileManager.default.temporaryDirectory
            self.fileURL = base.appendingPathComponent("my_spots.json")
        }
    }

    func load() -> Data? {
        try? Data(contentsOf: fileURL)
    }

    func save(_ data: Data) {
        let dir = fileURL.deletingLastPathComponent()
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        try? data.write(to: fileURL, options: [.atomic])
    }
}

/// In-memory persistence for isolated unit tests.
final class InMemoryMySpotPersistence: MySpotPersistence {
    private(set) var rawData: Data?

    init(rawData: Data? = nil) {
        self.rawData = rawData
    }

    func load() -> Data? { rawData }

    func save(_ data: Data) {
        rawData = data
    }
}

/// Trims whitespace and caps at `maxSpotNameLen` characters (grapheme clusters in Swift).
func sanitizeSpotName(_ raw: String) -> String {
    let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty else { return "" }
    if trimmed.count <= maxSpotNameLen {
        return trimmed
    }
    return String(trimmed.prefix(maxSpotNameLen))
}

/// Device-local saved places store (no account, no external deps, < 10 KB on disk).
/// Enforces the 10-spot-per-station cap and 40-character name cap on every mutation.
final class MySpotStore {
    private let persistence: MySpotPersistence
    private let now: () -> Int64
    private let idGenerator: () -> String
    private var spots: [MySpot] = []

    init(
        persistence: MySpotPersistence = FileMySpotPersistence(),
        now: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) },
        idGenerator: @escaping () -> String = { UUID().uuidString }
    ) {
        self.persistence = persistence
        self.now = now
        self.idGenerator = idGenerator
        self.spots = Self.loadInitial(from: persistence)
    }

    private static func loadInitial(from persistence: MySpotPersistence) -> [MySpot] {
        guard let data = persistence.load(),
              let decoded = try? JSONDecoder().decode([MySpot].self, from: data) else {
            return []
        }
        var seenIds = Set<String>()
        var perStation: [String: Int] = [:]
        var out: [MySpot] = []
        for item in decoded {
            if item.id.isBlank || item.stationId.isBlank { continue }
            if !item.eastM.isFinite || !item.northM.isFinite || !item.upM.isFinite { continue }
            if !seenIds.insert(item.id).inserted { continue }
            let count = perStation[item.stationId] ?? 0
            if count >= maxSpotsPerStation { continue }
            perStation[item.stationId] = count + 1
            let clean = sanitizeSpotName(item.name)
            let fallbackName = item.levelId.isBlank ? "Spot" : item.levelId
            var copy = item
            copy.name = clean.isEmpty ? fallbackName : clean
            out.append(copy)
        }
        return out
    }

    private func persist() {
        guard let data = try? JSONEncoder().encode(spots) else { return }
        persistence.save(data)
    }

    func all() -> [MySpot] { spots }

    func list(stationId: String) -> [MySpot] {
        spots.filter { $0.stationId == stationId }
    }

    func findById(_ id: String) -> MySpot? {
        spots.first { $0.id == id }
    }

    func findByPoi(stationId: String, poiId: String) -> MySpot? {
        spots.first { $0.stationId == stationId && $0.poiId == poiId }
    }

    func findByPoint(stationId: String, levelId: String, eastM: Double, northM: Double) -> MySpot? {
        spots.first {
            $0.stationId == stationId &&
                $0.poiId == nil &&
                $0.levelId == levelId &&
                hypot($0.eastM - eastM, $0.northM - northM) < pointMatchEpsilonM
        }
    }

    /// Saves a new spot or updates an existing spot matching `(stationId, poiId)`.
    /// Returns `.limitReached` without dropping any existing spot when the station already has 10 spots.
    @discardableResult
    func saveOrUpdate(
        stationId: String,
        poiId: String?,
        levelId: String,
        eastM: Double,
        northM: Double,
        upM: Double,
        name: String
    ) -> SaveSpotResult {
        let trimmed = sanitizeSpotName(name)
        let cleanName = trimmed.isEmpty ? (levelId.isBlank ? "Spot" : levelId) : trimmed
        if let poiId {
            if let idx = spots.firstIndex(where: { $0.stationId == stationId && $0.poiId == poiId }) {
                var updated = spots[idx]
                updated.levelId = levelId
                updated.eastM = eastM
                updated.northM = northM
                updated.upM = upM
                updated.name = cleanName
                spots[idx] = updated
                persist()
                return .updated(updated)
            }
        }
        let stationCount = spots.reduce(0) { $0 + ($1.stationId == stationId ? 1 : 0) }
        if stationCount >= maxSpotsPerStation {
            return .limitReached(limit: maxSpotsPerStation)
        }
        let created = MySpot(
            id: idGenerator(),
            stationId: stationId,
            poiId: poiId,
            levelId: levelId,
            eastM: eastM,
            northM: northM,
            upM: upM,
            name: cleanName,
            createdAtMs: now()
        )
        spots.insert(created, at: 0)
        persist()
        return .saved(created)
    }

    /// Toggles a POI in My Spots: removes if already saved, otherwise saves (subject to 10-spot limit).
    @discardableResult
    func togglePoi(
        stationId: String,
        poiId: String,
        levelId: String,
        eastM: Double,
        northM: Double,
        upM: Double,
        name: String
    ) -> SaveSpotResult {
        if let existing = findByPoi(stationId: stationId, poiId: poiId) {
            _ = remove(id: existing.id)
            return .removed(existing)
        }
        return saveOrUpdate(
            stationId: stationId,
            poiId: poiId,
            levelId: levelId,
            eastM: eastM,
            northM: northM,
            upM: upM,
            name: name
        )
    }

    /// Toggles a dropped map point in My Spots: removes if matched by id or coordinate, otherwise saves.
    @discardableResult
    func togglePoint(
        stationId: String,
        levelId: String,
        eastM: Double,
        northM: Double,
        upM: Double,
        name: String,
        savedSpotId: String? = nil
    ) -> SaveSpotResult {
        let existing = savedSpotId.flatMap { findById($0) }
            ?? findByPoint(stationId: stationId, levelId: levelId, eastM: eastM, northM: northM)
        if let existing {
            _ = remove(id: existing.id)
            return .removed(existing)
        }
        return saveOrUpdate(
            stationId: stationId,
            poiId: nil,
            levelId: levelId,
            eastM: eastM,
            northM: northM,
            upM: upM,
            name: name
        )
    }

    /// Renames a saved spot, trimming and capping at 40 characters. Blank names keep the existing name.
    @discardableResult
    func rename(id: String, newName: String) -> MySpot? {
        guard let idx = spots.firstIndex(where: { $0.id == id }) else { return nil }
        let clean = sanitizeSpotName(newName)
        guard !clean.isEmpty else { return spots[idx] }
        var updated = spots[idx]
        updated.name = clean
        spots[idx] = updated
        persist()
        return updated
    }

    /// Removes a saved spot by id, returning the removed record if present.
    @discardableResult
    func remove(id: String) -> MySpot? {
        guard let idx = spots.firstIndex(where: { $0.id == id }) else { return nil }
        let removed = spots.remove(at: idx)
        persist()
        return removed
    }

    /// Resolves a saved spot against the loaded `station` and `pois`.
    /// If `spot.poiId` no longer exists, degrades cleanly to a coordinate point on the matching
    /// `levelId` or the floor with the closest elevation `zM` to `spot.upM`.
    func resolve(_ spot: MySpot, station: PackageInfo, pois: [Poi]) -> ResolvedMySpot {
        if let pid = spot.poiId, let poi = pois.first(where: { $0.poiId == pid }) {
            let level = station.levels.first { $0.levelId == poi.levelId }
            let shortFromLevel = level.flatMap { $0.shortName.isBlank ? nil : $0.shortName }
            let shortFromFloor = station.floors.first {
                $0.canonicalLevelId == poi.levelId || $0.levelIds.contains(poi.levelId)
            }.flatMap { $0.shortName.isBlank ? nil : $0.shortName }
            let east = (poi.xyz.count > 0 && poi.xyz[0].isFinite) ? poi.xyz[0] : spot.eastM
            let north = (poi.xyz.count > 1 && poi.xyz[1].isFinite) ? poi.xyz[1] : spot.northM
            let up = (poi.xyz.count > 2 && poi.xyz[2].isFinite) ? poi.xyz[2] : (level?.zM ?? spot.upM)
            return ResolvedMySpot(
                spot: spot,
                poi: poi,
                resolvedLevelId: poi.levelId.isBlank ? spot.levelId : poi.levelId,
                floorShortName: shortFromLevel ?? shortFromFloor,
                eastM: east,
                northM: north,
                upM: up
            )
        }
        let resolvedLevel = resolveLevel(for: spot, in: station)
        return ResolvedMySpot(
            spot: spot,
            poi: nil,
            resolvedLevelId: resolvedLevel.levelId,
            floorShortName: resolvedLevel.shortName,
            eastM: spot.eastM,
            northM: spot.northM,
            upM: spot.upM
        )
    }

    func resolveAll(station: PackageInfo?, pois: [Poi]) -> [ResolvedMySpot] {
        guard let station, !station.stationId.isBlank else { return [] }
        return list(stationId: station.stationId).map { resolve($0, station: station, pois: pois) }
    }

    private func resolveLevel(for spot: MySpot, in station: PackageInfo) -> (levelId: String, shortName: String?) {
        if let exact = station.levels.first(where: { $0.levelId == spot.levelId }) {
            let short = !exact.shortName.isBlank
                ? exact.shortName
                : station.floors.first {
                    $0.canonicalLevelId == exact.levelId || $0.levelIds.contains(exact.levelId)
                }.flatMap { $0.shortName.isBlank ? nil : $0.shortName }
            return (exact.levelId, short)
        }
        if let floor = station.floors.first(where: {
            $0.canonicalLevelId == spot.levelId || $0.levelIds.contains(spot.levelId)
        }) {
            return (floor.canonicalLevelId, floor.shortName.isBlank ? nil : floor.shortName)
        }
        if let nearestFloor = station.floors.min(by: { abs($0.zM - spot.upM) < abs($1.zM - spot.upM) }) {
            return (nearestFloor.canonicalLevelId, nearestFloor.shortName.isBlank ? nil : nearestFloor.shortName)
        }
        if let nearestLevel = station.levels.min(by: { abs($0.zM - spot.upM) < abs($1.zM - spot.upM) }) {
            return (nearestLevel.levelId, nearestLevel.shortName.isBlank ? nil : nearestLevel.shortName)
        }
        return (spot.levelId, nil)
    }
}
