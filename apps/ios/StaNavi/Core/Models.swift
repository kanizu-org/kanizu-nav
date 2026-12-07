import Foundation

// The shapes of knz JSON results, trimmed to what the shell reads. Unknown
// fields are ignored and missing ones take a default, as the ABI may grow.
// Keys are snake_case on the wire; `KnzJSON.decoder` converts them.

enum KnzJSON {
    static let decoder: JSONDecoder = {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }()

    static func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try decoder.decode(type, from: Data(json.utf8))
    }

    /// A payload for a knz call: a JSON object, or "" for none.
    static func encode(_ object: [String: Any]?) -> String {
        guard let object, let data = try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]) else { return "" }
        return String(decoding: data, as: UTF8.self)
    }
}

extension KeyedDecodingContainer {
    /// The value at `key`, or `fallback` when it is missing or null.
    func value<T: Decodable>(_ key: Key, or fallback: T) throws -> T {
        try decodeIfPresent(T.self, forKey: key) ?? fallback
    }
}

/// A UI language by its BCP-47 tag. Package names resolve in all five; the
/// chrome reads `ui` (Japanese or English) until the full string table lands.
enum Lang: String, CaseIterable {
    case ja
    case en
    case zhHant = "zh-Hant"
    case zhHans = "zh-Hans"
    case ko

    var code: String { rawValue }

    /// The BCP-47 tag Rust and `Locale` take.
    var bcp47: String { rawValue }

    /// The language named in itself, as the picker shows it.
    var autonym: String {
        switch self {
        case .ja: return "日本語"
        case .en: return "English"
        case .zhHant: return "繁體中文"
        case .zhHans: return "简体中文"
        case .ko: return "한국어"
        }
    }

    /// Chrome language: Japanese for `.ja`, English otherwise.
    var ui: Lang { self == .ja ? .ja : .en }

    /// The locale Han glyphs are shaped for: Japanese, Traditional, Simplified or Korean forms.
    var locale: Locale { Locale(identifier: bcp47) }

    /// A BCP-47 tag as the Rust core reads it: zh-TW/zh-HK/zh-MO are Traditional,
    /// any other zh Simplified, empty is Japanese, anything else English.
    static func parse(_ tag: String?) -> Lang {
        let parts = (tag ?? "")
            .trimmingCharacters(in: .whitespaces)
            .lowercased()
            .split(whereSeparator: { $0 == "-" || $0 == "_" })
            .map(String.init)
        switch parts.first ?? "" {
        case "", "ja": return .ja
        case "ko": return .ko
        case "zh":
            let traditional = parts.dropFirst().contains { $0 == "hant" || $0 == "tw" || $0 == "hk" || $0 == "mo" }
            return traditional ? .zhHant : .zhHans
        default: return .en
        }
    }
}

/// The Japanese physical-signage line is always shaped as Japanese, whatever the UI language.
let japaneseSignageLocale = Locale(identifier: "ja")

/// A localized string from a package or the UI copy. Package text from the
/// Rust core carries all five languages already resolved, the `ja-Hira`
/// reading, and `_generic` / `_fallback` when `ja` is not the text on a sign.
/// UI copy has `ja` and `en` only.
struct L10n: Decodable, Hashable {
    var ja: String
    var en: String
    var zhHant: String?
    var zhHans: String?
    var ko: String?
    var jaHira: String?
    var generic = false
    var fallback: [String] = []

    init(_ ja: String, _ en: String) {
        self.ja = ja
        self.en = en
    }

    // `convertFromSnakeCase` leaves hyphenated keys and leading underscores as they are.
    enum CodingKeys: String, CodingKey {
        case ja, en, ko
        case zhHant = "zh-Hant"
        case zhHans = "zh-Hans"
        case jaHira = "ja-Hira"
        case generic = "_generic"
        case fallback = "_fallback"
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        ja = try c.value(.ja, or: "")
        en = try c.value(.en, or: "")
        zhHant = try c.decodeIfPresent(String.self, forKey: .zhHant)
        zhHans = try c.decodeIfPresent(String.self, forKey: .zhHans)
        ko = try c.decodeIfPresent(String.self, forKey: .ko)
        jaHira = try c.decodeIfPresent(String.self, forKey: .jaHira)
        generic = (try? c.decodeIfPresent(Bool.self, forKey: .generic)) ?? false
        fallback = (try? c.decodeIfPresent([String].self, forKey: .fallback)) ?? []
    }

    private static func filled(_ text: String?) -> String? {
        guard let text, !text.isBlank else { return nil }
        return text
    }

    /// The text for `lang`: its own, else English (the chrome fallback), else Japanese.
    func get(_ lang: Lang) -> String {
        switch lang {
        case .ja: return ja.isBlank ? en : ja
        case .en: return en.isBlank ? ja : en
        case .zhHant: return Self.filled(zhHant) ?? get(.en)
        case .zhHans: return Self.filled(zhHans) ?? get(.en)
        case .ko: return Self.filled(ko) ?? get(.en)
        }
    }

    /// The Japanese physical-signage second line: `ja` when the UI is not
    /// Japanese, the shown text differs from it, and it is a real sign (not a
    /// generic label or another language standing in for it).
    func secondaryJa(_ lang: Lang) -> String? {
        guard lang != .ja, !generic, !fallback.contains("ja"), !ja.isBlank, ja != get(lang) else { return nil }
        return ja
    }

    /// The line under the first: English under Japanese, the Japanese sign
    /// under any other language; nil when it says the same thing.
    func other(_ lang: Lang) -> String? {
        guard lang == .ja else { return secondaryJa(lang) }
        let english = get(.en)
        return english == get(.ja) ? nil : english
    }
}

extension String {
    var isBlank: Bool { trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
}

// MARK: - Package

struct PackageInfo: Decodable, Equatable {
    var stationId: String
    var name: L10n
    var generation: Int64
    var schemaVersion: String
    var levels: [Level]
    var floors: [FloorGroup]

    enum CodingKeys: String, CodingKey { case stationId, name, generation, schemaVersion, levels, floors }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        stationId = try c.value(.stationId, or: "")
        name = try c.value(.name, or: L10n("", ""))
        generation = try c.value(.generation, or: 0)
        schemaVersion = try c.value(.schemaVersion, or: "")
        levels = try c.value(.levels, or: [])
        floors = try c.value(.floors, or: [])
    }
}

struct Level: Decodable, Equatable {
    var levelId: String
    var floor: Int?
    var name: L10n
    var shortName: String
    var ordinal: Int
    var zM: Double

    enum CodingKeys: String, CodingKey { case levelId, floor, name, shortName, ordinal, zM }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        levelId = try c.decode(String.self, forKey: .levelId)
        floor = try c.decodeIfPresent(Int.self, forKey: .floor)
        name = try c.value(.name, or: L10n("", ""))
        shortName = try c.value(.shortName, or: "")
        ordinal = try c.value(.ordinal, or: 0)
        zM = try c.value(.zM, or: 0)
    }
}

/// One drawn storey; several IMDF levels may share it. Its index in `PackageInfo.floors` is the map's floor index.
struct FloorGroup: Decodable, Equatable {
    var canonicalLevelId: String
    var levelIds: [String]
    var shortName: String
    var zM: Double

    enum CodingKeys: String, CodingKey { case canonicalLevelId, levelIds, shortName, zM }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        canonicalLevelId = try c.decode(String.self, forKey: .canonicalLevelId)
        levelIds = try c.value(.levelIds, or: [])
        shortName = try c.value(.shortName, or: "")
        zM = try c.value(.zM, or: 0)
    }
}

struct Poi: Decodable, Hashable, Identifiable {
    var poiId: String
    var name: L10n
    var category: String
    var stanaviIcon: String?
    var levelId: String
    var nodeId: Int64?
    var fareZoneId: String?
    var xyz: [Double]
    var accessible: Bool
    var stepFreeReachable: Bool
    var hidden: Bool
    /// Walking seconds and metres from where the traveller is, when the search ranked by walking (`rank_by_walking`).
    var walkS: Double?
    var walkM: Double?
    /// `same_zone`, `via_gate` or `unreachable` relative to the traveller's fare zone.
    var zoneRelation: String?
    /// The lift, escalator or gate itself is out of service right now (ranked walking searches only).
    var outOfService: Bool = false

    var id: String { poiId }

    /// Whole minutes for a row, rounded the way the route preview rounds its ETA.
    var walkMinutes: Int? { walkS.map { max(1, Int(($0 / 60).rounded())) } }
    var isViaGate: Bool { zoneRelation == "via_gate" }

    /// The #1 result earns the full-width card only when it was ranked by walking,
    /// is on the traveller's side of the gates, and is in service.
    static func hero(of results: [Poi]) -> Poi? {
        guard let first = results.first, first.walkS != nil, !first.isViaGate, !first.outOfService else { return nil }
        return first
    }

    enum CodingKeys: String, CodingKey {
        case poiId, name, category, stanaviIcon, levelId, nodeId, fareZoneId, xyz, accessible, stepFreeReachable, hidden
        case walkS, walkM, zoneRelation, outOfService
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        poiId = try c.decode(String.self, forKey: .poiId)
        name = try c.value(.name, or: L10n("", ""))
        category = try c.value(.category, or: "")
        stanaviIcon = try c.decodeIfPresent(String.self, forKey: .stanaviIcon)
        levelId = try c.value(.levelId, or: "")
        nodeId = try c.decodeIfPresent(Int64.self, forKey: .nodeId)
        fareZoneId = try c.decodeIfPresent(String.self, forKey: .fareZoneId)
        xyz = try c.value(.xyz, or: [])
        accessible = try c.value(.accessible, or: false)
        stepFreeReachable = try c.value(.stepFreeReachable, or: false)
        hidden = try c.value(.hidden, or: false)
        walkS = try c.decodeIfPresent(Double.self, forKey: .walkS)
        walkM = try c.decodeIfPresent(Double.self, forKey: .walkM)
        zoneRelation = try c.decodeIfPresent(String.self, forKey: .zoneRelation)
        outOfService = try c.value(.outOfService, or: false)
    }
}

struct CategoryChip: Decodable, Hashable, Identifiable {
    var id: String
    var label: L10n
    var iconId: String
    var count: Int
    var isQuick: Bool

    enum CodingKeys: String, CodingKey { case id, label, iconId, count, isQuick }

    init(id: String, label: L10n, iconId: String, count: Int, isQuick: Bool = true) {
        self.id = id
        self.label = label
        self.iconId = iconId
        self.count = count
        self.isQuick = isQuick
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        label = try c.value(.label, or: L10n("", ""))
        iconId = try c.value(.iconId, or: "poi_default_other")
        count = try c.value(.count, or: 0)
        isQuick = try c.value(.isQuick, or: false)
    }
}

struct CategoriesResult: Decodable {
    var hasZones: Bool
    var chips: [CategoryChip]
    var categories: [CategoryChip]

    enum CodingKeys: String, CodingKey { case hasZones, chips, categories }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        hasZones = try c.value(.hasZones, or: false)
        chips = try c.value(.chips, or: [])
        categories = try c.value(.categories, or: [])
    }
}

struct SearchResult: Decodable {
    var hits: [Poi]
    var recovery: SearchRecovery?

    enum CodingKeys: String, CodingKey { case hits, recovery }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        hits = try c.value(.hits, or: [])
        recovery = try c.decodeIfPresent(SearchRecovery.self, forKey: .recovery)
    }
}

/// Counterfactuals for an empty result set (ADR-05: never relaxes step-free or accessible filters).
struct SearchRecovery: Decodable, Equatable {
    struct OtherZone: Decodable, Equatable {
        var paid: String
        var count: Int
    }
    struct OtherFloors: Decodable, Equatable {
        var count: Int
    }
    var otherZone: OtherZone?
    var otherFloors: OtherFloors?
}

// MARK: - Routing and guidance

struct RoutePlan: Decodable, Equatable {
    var outcome: String
    var distanceM: Double
    var durationS: Double
    var profile: String
    var stepFree: Bool
    var staleOverlayWarning: Bool
    var guidance: Guidance?

    var isRoute: Bool { outcome == "route" }

    enum CodingKeys: String, CodingKey { case outcome, distanceM, durationS, profile, stepFree, staleOverlayWarning, guidance }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        outcome = try c.decode(String.self, forKey: .outcome)
        distanceM = try c.value(.distanceM, or: 0)
        durationS = try c.value(.durationS, or: 0)
        profile = try c.value(.profile, or: "")
        stepFree = try c.value(.stepFree, or: false)
        staleOverlayWarning = try c.value(.staleOverlayWarning, or: false)
        guidance = try c.decodeIfPresent(Guidance.self, forKey: .guidance)
    }
}

struct RouteSummary: Decodable, Equatable {
    var distanceM: Double
    var durationS: Double
    var levelIds: [String]
    var gates: Int
    var outdoorM: Double
    var stepFree: Bool

    enum CodingKeys: String, CodingKey { case distanceM, durationS, levelIds, gates, outdoorM, stepFree }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        distanceM = try c.value(.distanceM, or: 0)
        durationS = try c.value(.durationS, or: 0)
        levelIds = try c.value(.levelIds, or: [])
        gates = try c.value(.gates, or: 0)
        outdoorM = try c.value(.outdoorM, or: 0)
        stepFree = try c.value(.stepFree, or: false)
    }
}

struct Guidance: Decodable, Equatable {
    var cumulativeM: [Double]
    var points: [GuidePoint]
    var steps: [GuideStep]
    var summary: RouteSummary?

    var totalM: Double { cumulativeM.last ?? 0 }

    enum CodingKeys: String, CodingKey { case cumulativeM, points, steps, summary }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        cumulativeM = try c.value(.cumulativeM, or: [])
        points = try c.value(.points, or: [])
        steps = try c.value(.steps, or: [])
        summary = try c.decodeIfPresent(RouteSummary.self, forKey: .summary)
    }
}

struct GuidePoint: Decodable, Equatable {
    var level: Int
    var xyz: [Double]

    enum CodingKeys: String, CodingKey { case level, xyz }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        level = try c.value(.level, or: 0)
        xyz = try c.value(.xyz, or: [])
    }
}

struct GuideStep: Decodable, Equatable {
    var instruction: L10n
    var maneuver: String
    var distanceM: Double
    var durationS: Double
    var cumulativeM: Double
    var levelId: String?
    var stepFree: Bool

    enum CodingKeys: String, CodingKey { case instruction, maneuver, distanceM, durationS, cumulativeM, levelId, stepFree }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        instruction = try c.value(.instruction, or: L10n("", ""))
        maneuver = try c.value(.maneuver, or: "")
        distanceM = try c.value(.distanceM, or: 0)
        durationS = try c.value(.durationS, or: 0)
        cumulativeM = try c.value(.cumulativeM, or: 0)
        levelId = try c.decodeIfPresent(String.self, forKey: .levelId)
        stepFree = try c.value(.stepFree, or: true)
    }
}

struct RouteProgress: Decodable, Equatable {
    var progressM: Double
    var remainingM: Double
    var remainingS: Double
    var stepIndex: Int
    var state: String
    var matchedXyz: [Double]

    enum CodingKeys: String, CodingKey { case progressM, remainingM, remainingS, stepIndex, state, matchedXyz }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        progressM = try c.value(.progressM, or: 0)
        remainingM = try c.value(.remainingM, or: 0)
        remainingS = try c.value(.remainingS, or: 0)
        stepIndex = try c.value(.stepIndex, or: 0)
        state = try c.value(.state, or: "")
        matchedXyz = try c.value(.matchedXyz, or: [])
    }
}

// MARK: - Positioning

struct Estimate: Decodable, Equatable {
    var xyz: [Double]
    var levelId: String?
    var floorShortName: String?
    var seq: Int64
    var accuracyM: Double
    var tier: String

    enum CodingKeys: String, CodingKey { case xyz, levelId, floorShortName, seq, accuracyM, tier }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        xyz = try c.value(.xyz, or: [])
        levelId = try c.decodeIfPresent(String.self, forKey: .levelId)
        floorShortName = try c.decodeIfPresent(String.self, forKey: .floorShortName)
        seq = try c.value(.seq, or: 0)
        accuracyM = try c.value(.accuracyM, or: 0)
        tier = try c.value(.tier, or: "")
    }
}

struct PositionResult: Decodable {
    var estimate: Estimate?
    var routeProgress: RouteProgress?

    enum CodingKeys: String, CodingKey { case estimate, routeProgress }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        estimate = try c.decodeIfPresent(Estimate.self, forKey: .estimate)
        routeProgress = try c.decodeIfPresent(RouteProgress.self, forKey: .routeProgress)
    }
}

// MARK: - Map

struct LabelInfo: Decodable, Equatable {
    var labelId: Int
    var kind: String
    var floor: Int
    var levelId: String?
    var tier: Int
    var name: L10n?
    var poiId: String?
    var category: String?
    var stanaviIcon: String?

    enum CodingKeys: String, CodingKey { case labelId, kind, floor, levelId, tier, name, poiId, category, stanaviIcon }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        labelId = try c.decode(Int.self, forKey: .labelId)
        kind = try c.value(.kind, or: "poi")
        floor = try c.value(.floor, or: 0)
        levelId = try c.decodeIfPresent(String.self, forKey: .levelId)
        tier = try c.value(.tier, or: 2)
        name = try c.decodeIfPresent(L10n.self, forKey: .name)
        poiId = try c.decodeIfPresent(String.self, forKey: .poiId)
        category = try c.decodeIfPresent(String.self, forKey: .category)
        stanaviIcon = try c.decodeIfPresent(String.self, forKey: .stanaviIcon)
    }
}

struct LabelCatalog: Decodable {
    var labels: [LabelInfo]

    enum CodingKeys: String, CodingKey { case labels }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        labels = try c.value(.labels, or: [])
    }
}

struct PickResult: Decodable {
    var hit: PickHit?

    enum CodingKeys: String, CodingKey { case hit }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        hit = try c.decodeIfPresent(PickHit.self, forKey: .hit)
    }
}

struct PickHit: Decodable {
    var floor: Int
    var levelId: String?
    var unitId: String?
    var poiId: String?
    var enu: [Double]

    enum CodingKeys: String, CodingKey { case floor, levelId, unitId, poiId, enu }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        floor = try c.value(.floor, or: 0)
        levelId = try c.decodeIfPresent(String.self, forKey: .levelId)
        unitId = try c.decodeIfPresent(String.self, forKey: .unitId)
        poiId = try c.decodeIfPresent(String.self, forKey: .poiId)
        enu = try c.value(.enu, or: [])
    }
}

/// `map.route_floors`: the levels the active route is walked on, in order.
struct RouteFloors: Decodable {
    var floors: [RouteFloor]

    enum CodingKeys: String, CodingKey { case floors }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        floors = try c.value(.floors, or: [])
    }
}

struct RouteFloor: Decodable, Equatable {
    var legIndex: Int
    var levelId: String
    var floorIndex: Int?
    var shortName: String?
    /// Where the leg leaves for the next one.
    var nextAnchor: RouteAnchor?
    /// Where the leg arrived from the previous one.
    var prevAnchor: RouteAnchor?

    enum CodingKeys: String, CodingKey { case legIndex, levelId, floorIndex, shortName, nextAnchor, prevAnchor }

    init(legIndex: Int, levelId: String, floorIndex: Int?, shortName: String?, nextAnchor: RouteAnchor?, prevAnchor: RouteAnchor?) {
        self.legIndex = legIndex
        self.levelId = levelId
        self.floorIndex = floorIndex
        self.shortName = shortName
        self.nextAnchor = nextAnchor
        self.prevAnchor = prevAnchor
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        legIndex = try c.value(.legIndex, or: 0)
        levelId = try c.value(.levelId, or: "")
        floorIndex = try c.decodeIfPresent(Int.self, forKey: .floorIndex)
        shortName = try c.decodeIfPresent(String.self, forKey: .shortName)
        nextAnchor = try c.decodeIfPresent(RouteAnchor.self, forKey: .nextAnchor)
        prevAnchor = try c.decodeIfPresent(RouteAnchor.self, forKey: .prevAnchor)
    }
}

/// A landing where a route changes level, on the leg's own level.
struct RouteAnchor: Decodable, Equatable {
    var eastM: Double
    var northM: Double
    var toLevelId: String
    var toFloorIndex: Int?
    var connector: String?

    enum CodingKeys: String, CodingKey { case eastM, northM, toLevelId, toFloorIndex, connector }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        eastM = try c.value(.eastM, or: 0)
        northM = try c.value(.northM, or: 0)
        toLevelId = try c.value(.toLevelId, or: "")
        toFloorIndex = try c.decodeIfPresent(Int.self, forKey: .toFloorIndex)
        connector = try c.decodeIfPresent(String.self, forKey: .connector)
    }
}
