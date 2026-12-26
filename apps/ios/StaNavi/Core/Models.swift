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

/// A UI language by its BCP-47 tag. Package names and UI strings resolve in all
/// five; `ui` is the 2-language locale for Rust `nav.*` calls until PR-F7 lands.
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
/// Rust core and generated UI copy carry all five languages; package text may
/// also carry the `ja-Hira` reading and `_generic` / `_fallback` when `ja` is
/// not the text on a sign.
struct L10n: Decodable, Hashable {
    var ja: String
    var en: String
    var zhHant: String?
    var zhHans: String?
    var ko: String?
    var jaHira: String?
    var generic = false
    var fallback: [String] = []

    init(
        _ ja: String,
        _ en: String,
        zhHant: String? = nil,
        zhHans: String? = nil,
        ko: String? = nil
    ) {
        self.ja = ja
        self.en = en
        self.zhHant = zhHant
        self.zhHans = zhHans
        self.ko = ko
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
    /// Coin-locker bays by size, counted from the package's `3d/instances.json`; nil when none stand here.
    var lockerBays: LockerBays?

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
        case walkS, walkM, zoneRelation, outOfService, lockerBays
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
        lockerBays = try c.decodeIfPresent(LockerBays.self, forKey: .lockerBays)
    }
}

/// Coin-locker bays by size: how many bays stand, not compartments, prices or availability.
struct LockerBays: Decodable, Hashable {
    var small: Int
    var medium: Int
    var large: Int

    var total: Int { small + medium + large }

    init(small: Int = 0, medium: Int = 0, large: Int = 0) {
        self.small = small
        self.medium = medium
        self.large = large
    }

    enum CodingKeys: String, CodingKey { case small, medium, large }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        small = try c.value(.small, or: 0)
        medium = try c.value(.medium, or: 0)
        large = try c.value(.large, or: 0)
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
    /// A minimum width was asked for and some stretch of the route does not state its width.
    var widthUnverified: Bool
    var guidance: Guidance?

    var isRoute: Bool { outcome == "route" }
    var warnings: RouteWarnings { RouteWarnings(staleOverlay: staleOverlayWarning, widthUnverified: widthUnverified) }

    enum CodingKeys: String, CodingKey { case outcome, distanceM, durationS, profile, stepFree, staleOverlayWarning, widthUnverified, guidance }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        outcome = try c.decode(String.self, forKey: .outcome)
        distanceM = try c.value(.distanceM, or: 0)
        durationS = try c.value(.durationS, or: 0)
        profile = try c.value(.profile, or: "")
        stepFree = try c.value(.stepFree, or: false)
        staleOverlayWarning = try c.value(.staleOverlayWarning, or: false)
        widthUnverified = try c.value(.widthUnverified, or: false)
        guidance = try c.decodeIfPresent(Guidance.self, forKey: .guidance)
    }
}

/// What a route cannot vouch for: outage data that is not provably fresh, and a required
/// width some stretch does not state. Decoded from `route.warnings`, or taken from a plan.
struct RouteWarnings: Decodable, Equatable {
    var staleOverlay = false
    var widthUnverified = false

    var isEmpty: Bool { !staleOverlay && !widthUnverified }

    /// The warning texts, in the order the UI shows them.
    var texts: [L10n] {
        (staleOverlay ? [Str.routeStaleOverlay] : []) + (widthUnverified ? [Str.routeWidthUnverified] : [])
    }

    /// The texts of warnings `self` raises that `previous` did not.
    func added(since previous: RouteWarnings) -> [L10n] {
        RouteWarnings(
            staleOverlay: staleOverlay && !previous.staleOverlay,
            widthUnverified: widthUnverified && !previous.widthUnverified
        ).texts
    }

    enum CodingKeys: String, CodingKey {
        case staleOverlay = "staleOverlayWarning"
        case widthUnverified
    }

    init(staleOverlay: Bool = false, widthUnverified: Bool = false) {
        self.staleOverlay = staleOverlay
        self.widthUnverified = widthUnverified
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        staleOverlay = try c.value(.staleOverlay, or: false)
        widthUnverified = try c.value(.widthUnverified, or: false)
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
    var assetId: String?
    var stepFree: Bool
    var landmarkPoiId: String?

    enum CodingKeys: String, CodingKey { case instruction, maneuver, distanceM, durationS, cumulativeM, levelId, assetId, stepFree, landmarkPoiId }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        instruction = try c.value(.instruction, or: L10n("", ""))
        maneuver = try c.value(.maneuver, or: "")
        distanceM = try c.value(.distanceM, or: 0)
        durationS = try c.value(.durationS, or: 0)
        cumulativeM = try c.value(.cumulativeM, or: 0)
        levelId = try c.decodeIfPresent(String.self, forKey: .levelId)
        assetId = try c.decodeIfPresent(String.self, forKey: .assetId)
        stepFree = try c.value(.stepFree, or: true)
        landmarkPoiId = try c.decodeIfPresent(String.self, forKey: .landmarkPoiId)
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

struct VerticalView: Decodable, Equatable {
    var mode: String?

    enum CodingKeys: String, CodingKey { case mode }

    init(mode: String? = nil) {
        self.mode = mode
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        mode = try c.decodeIfPresent(String.self, forKey: .mode)
    }
}

struct BaroTelemetry: Decodable, Equatable {
    var rawHpa: Double?
    var filteredHpa: Double?
    var altitudeM: Double?
    var quarantined: Bool
    var pistonSpikeRejected: Bool
    var transitionConfirmed: Bool
    var spikesRejectedTotal: Int

    enum CodingKeys: String, CodingKey {
        case rawHpa, filteredHpa, altitudeM, quarantined, pistonSpikeRejected, transitionConfirmed, spikesRejectedTotal
    }

    init(
        rawHpa: Double? = nil,
        filteredHpa: Double? = nil,
        altitudeM: Double? = nil,
        quarantined: Bool = false,
        pistonSpikeRejected: Bool = false,
        transitionConfirmed: Bool = false,
        spikesRejectedTotal: Int = 0
    ) {
        self.rawHpa = rawHpa
        self.filteredHpa = filteredHpa
        self.altitudeM = altitudeM
        self.quarantined = quarantined
        self.pistonSpikeRejected = pistonSpikeRejected
        self.transitionConfirmed = transitionConfirmed
        self.spikesRejectedTotal = spikesRejectedTotal
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        rawHpa = try c.decodeIfPresent(Double.self, forKey: .rawHpa)
        filteredHpa = try c.decodeIfPresent(Double.self, forKey: .filteredHpa)
        altitudeM = try c.decodeIfPresent(Double.self, forKey: .altitudeM)
        quarantined = try c.value(.quarantined, or: false)
        pistonSpikeRejected = try c.value(.pistonSpikeRejected, or: false)
        transitionConfirmed = try c.value(.transitionConfirmed, or: false)
        spikesRejectedTotal = try c.value(.spikesRejectedTotal, or: 0)
    }
}

struct RadioTelemetry: Decodable, Equatable {
    var source: String?
    var verdict: String?
    var mahalanobisD2: Double?

    enum CodingKeys: String, CodingKey { case source, verdict, mahalanobisD2 }

    init(source: String? = nil, verdict: String? = nil, mahalanobisD2: Double? = nil) {
        self.source = source
        self.verdict = verdict
        self.mahalanobisD2 = mahalanobisD2
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        source = try c.decodeIfPresent(String.self, forKey: .source)
        verdict = try c.decodeIfPresent(String.self, forKey: .verdict)
        mahalanobisD2 = try c.decodeIfPresent(Double.self, forKey: .mahalanobisD2)
    }
}

struct Estimate: Decodable, Equatable {
    var xyz: [Double]
    var levelId: String?
    var floorShortName: String?
    var seq: Int64
    var accuracyM: Double
    var headingDeg: Double?
    var tier: String
    var nodeId: Int?
    var edgeId: Int?
    var hypotheses: Int?
    var floorLocked: Bool
    var floorConfidence: Double
    var relocated: Bool
    var suggestedLevelId: String?
    var zoneAmbiguous: Bool
    var vertical: VerticalView?
    var baro: BaroTelemetry?
    var radio: RadioTelemetry?

    enum CodingKeys: String, CodingKey {
        case xyz, levelId, floorShortName, seq, accuracyM, headingDeg, tier, nodeId, edgeId, hypotheses
        case floorLocked, floorConfidence, relocated, suggestedLevelId, zoneAmbiguous
        case vertical, baro, radio
    }

    init(
        xyz: [Double] = [],
        levelId: String? = nil,
        floorShortName: String? = nil,
        seq: Int64 = 0,
        accuracyM: Double = 0,
        headingDeg: Double? = nil,
        tier: String = "",
        nodeId: Int? = nil,
        edgeId: Int? = nil,
        hypotheses: Int? = nil,
        floorLocked: Bool = true,
        floorConfidence: Double = 1.0,
        relocated: Bool = false,
        suggestedLevelId: String? = nil,
        zoneAmbiguous: Bool = false,
        vertical: VerticalView? = nil,
        baro: BaroTelemetry? = nil,
        radio: RadioTelemetry? = nil
    ) {
        self.xyz = xyz
        self.levelId = levelId
        self.floorShortName = floorShortName
        self.seq = seq
        self.accuracyM = accuracyM
        self.headingDeg = headingDeg
        self.tier = tier
        self.nodeId = nodeId
        self.edgeId = edgeId
        self.hypotheses = hypotheses
        self.floorLocked = floorLocked
        self.floorConfidence = floorConfidence
        self.relocated = relocated
        self.suggestedLevelId = suggestedLevelId
        self.zoneAmbiguous = zoneAmbiguous
        self.vertical = vertical
        self.baro = baro
        self.radio = radio
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        xyz = try c.value(.xyz, or: [])
        levelId = try c.decodeIfPresent(String.self, forKey: .levelId)
        floorShortName = try c.decodeIfPresent(String.self, forKey: .floorShortName)
        seq = try c.value(.seq, or: 0)
        accuracyM = try c.value(.accuracyM, or: 0)
        headingDeg = try c.decodeIfPresent(Double.self, forKey: .headingDeg)
        tier = try c.value(.tier, or: "")
        nodeId = try c.decodeIfPresent(Int.self, forKey: .nodeId)
        edgeId = try c.decodeIfPresent(Int.self, forKey: .edgeId)
        hypotheses = try c.decodeIfPresent(Int.self, forKey: .hypotheses)
        floorLocked = try c.value(.floorLocked, or: true)
        floorConfidence = try c.value(.floorConfidence, or: 1.0)
        relocated = try c.value(.relocated, or: false)
        suggestedLevelId = try c.decodeIfPresent(String.self, forKey: .suggestedLevelId)
        zoneAmbiguous = try c.value(.zoneAmbiguous, or: false)
        vertical = try c.decodeIfPresent(VerticalView.self, forKey: .vertical)
        baro = try c.decodeIfPresent(BaroTelemetry.self, forKey: .baro)
        radio = try c.decodeIfPresent(RadioTelemetry.self, forKey: .radio)
    }
}

struct MapViewState: Decodable, Equatable {
    var azimuthRad: Double?
}

struct QuickPick: Decodable, Equatable, Identifiable {
    var kind: String
    var nodeId: Int64
    var levelId: String
    var poiId: String?
    var labelJa: String
    var labelEn: String

    var id: String { poiId ?? "node-\(nodeId)" }

    func label(_ lang: Lang) -> String {
        if lang == .ja {
            return labelJa.isBlank ? labelEn : labelJa
        }
        return labelEn.isBlank ? labelJa : labelEn
    }

    enum CodingKeys: String, CodingKey {
        case kind, nodeId, levelId, poiId, labelJa, labelEn
    }

    init(
        kind: String = "gate",
        nodeId: Int64 = 0,
        levelId: String = "",
        poiId: String? = nil,
        labelJa: String = "",
        labelEn: String = ""
    ) {
        self.kind = kind
        self.nodeId = nodeId
        self.levelId = levelId
        self.poiId = poiId
        self.labelJa = labelJa
        self.labelEn = labelEn
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.value(.kind, or: "gate")
        nodeId = try c.value(.nodeId, or: 0)
        levelId = try c.value(.levelId, or: "")
        poiId = try c.decodeIfPresent(String.self, forKey: .poiId)
        labelJa = try c.value(.labelJa, or: "")
        labelEn = try c.value(.labelEn, or: "")
    }
}

struct QuickPicksResult: Decodable {
    var picks: [QuickPick]

    enum CodingKeys: String, CodingKey { case picks }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        picks = try c.value(.picks, or: [])
    }
}

struct AnchorResult: Decodable, Equatable {
    var anchorId: String?
    var matched: String
    var nodeId: Int64?
    var levelId: String
    var facingDeg: Double?
    var to: String?

    enum CodingKeys: String, CodingKey { case anchorId, matched, nodeId, levelId, facingDeg, to }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        anchorId = try c.decodeIfPresent(String.self, forKey: .anchorId)
        matched = try c.value(.matched, or: "")
        nodeId = try c.decodeIfPresent(Int64.self, forKey: .nodeId)
        levelId = try c.value(.levelId, or: "")
        facingDeg = try c.decodeIfPresent(Double.self, forKey: .facingDeg)
        to = try c.decodeIfPresent(String.self, forKey: .to)
    }
}

struct PositionResult: Decodable {
    var estimate: Estimate?
    var routeProgress: RouteProgress?
    var nav: NavState?
    var anchor: AnchorResult?
    var to: String?
    /// The active route's revision while guidance is active; `guidance` comes with it when this fix replaced the route.
    var routeRevision: Int64?
    var guidance: Guidance?

    enum CodingKeys: String, CodingKey { case estimate, routeProgress, nav, anchor, to, routeRevision, guidance }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        estimate = try c.decodeIfPresent(Estimate.self, forKey: .estimate)
        routeProgress = try c.decodeIfPresent(RouteProgress.self, forKey: .routeProgress)
        nav = try c.decodeIfPresent(NavState.self, forKey: .nav)
        anchor = try c.decodeIfPresent(AnchorResult.self, forKey: .anchor)
        to = try c.decodeIfPresent(String.self, forKey: .to)
        routeRevision = try c.decodeIfPresent(Int64.self, forKey: .routeRevision)
        guidance = try c.decodeIfPresent(Guidance.self, forKey: .guidance)
    }
}

// MARK: - Active Navigation (`nav.*`)

struct NavFence: Decodable, Equatable {
    var packageGeneration: Int64
    var overlayRevision: Int64

    enum CodingKeys: String, CodingKey { case packageGeneration, overlayRevision }

    init(packageGeneration: Int64 = 0, overlayRevision: Int64 = 0) {
        self.packageGeneration = packageGeneration
        self.overlayRevision = overlayRevision
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        packageGeneration = try c.value(.packageGeneration, or: 0)
        overlayRevision = try c.value(.overlayRevision, or: 0)
    }
}

struct LevelRef: Decodable, Equatable {
    var levelId: String
    var shortName: String

    enum CodingKeys: String, CodingKey { case levelId, shortName }

    init(levelId: String = "", shortName: String = "") {
        self.levelId = levelId
        self.shortName = shortName
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        levelId = try c.value(.levelId, or: "")
        shortName = try c.value(.shortName, or: "")
    }
}

struct RerouteOffer: Decodable, Equatable {
    var deltaS: Double
    var deltaM: Double
    var newDurationS: Double
    var newDistanceM: Double
    var fareGateChange: Bool

    enum CodingKeys: String, CodingKey { case deltaS, deltaM, newDurationS, newDistanceM, fareGateChange }

    init(deltaS: Double = 0, deltaM: Double = 0, newDurationS: Double = 0, newDistanceM: Double = 0, fareGateChange: Bool = false) {
        self.deltaS = deltaS
        self.deltaM = deltaM
        self.newDurationS = newDurationS
        self.newDistanceM = newDistanceM
        self.fareGateChange = fareGateChange
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        deltaS = try c.value(.deltaS, or: 0)
        deltaM = try c.value(.deltaM, or: 0)
        newDurationS = try c.value(.newDurationS, or: 0)
        newDistanceM = try c.value(.newDistanceM, or: 0)
        fareGateChange = try c.value(.fareGateChange, or: false)
    }
}

struct TripPhase: Decodable, Equatable {
    var kind: String
    var maneuver: Int
    var stage: String?
    var transition: Int
    var offer: RerouteOffer?
    var observed: LevelRef?
    var expected: LevelRef?
    var resume: String?

    var isGuiding: Bool { kind == "guiding" }
    var isTransition: Bool { kind == "transition" }
    var isOffRoute: Bool { kind == "off_route" }
    var isWrongFloor: Bool { kind == "wrong_floor" }
    var isArriving: Bool { kind == "arriving" }
    var isArrived: Bool { kind == "arrived" }
    var isPaused: Bool { kind == "paused" }
    var isEnded: Bool { kind == "ended" }
    /// The core withdrew the route (ADR-05): no step to follow until a new route replaces it.
    var isBlocked: Bool { kind == "blocked" }

    enum CodingKeys: String, CodingKey { case kind, maneuver, stage, transition, offer, observed, expected, resume }

    init(
        kind: String = "guiding",
        maneuver: Int = 0,
        stage: String? = nil,
        transition: Int = 0,
        offer: RerouteOffer? = nil,
        observed: LevelRef? = nil,
        expected: LevelRef? = nil,
        resume: String? = nil
    ) {
        self.kind = kind
        self.maneuver = maneuver
        self.stage = stage
        self.transition = transition
        self.offer = offer
        self.observed = observed
        self.expected = expected
        self.resume = resume
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.value(.kind, or: "guiding")
        maneuver = try c.value(.maneuver, or: 0)
        stage = try c.decodeIfPresent(String.self, forKey: .stage)
        transition = try c.value(.transition, or: 0)
        offer = try c.decodeIfPresent(RerouteOffer.self, forKey: .offer)
        observed = try c.decodeIfPresent(LevelRef.self, forKey: .observed)
        expected = try c.decodeIfPresent(LevelRef.self, forKey: .expected)
        resume = try c.decodeIfPresent(String.self, forKey: .resume)
    }
}

struct BannerText: Decodable, Equatable {
    var text: String
    var lang: String

    enum CodingKeys: String, CodingKey { case text, lang }

    init(text: String = "", lang: String = "ja") {
        self.text = text
        self.lang = lang
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        text = try c.value(.text, or: "")
        lang = try c.value(.lang, or: "ja")
    }
}

struct NavLookahead: Decodable, Equatable {
    var glyph: String
    var text: BannerText

    enum CodingKeys: String, CodingKey { case glyph, text }

    init(glyph: String = "continue", text: BannerText = BannerText()) {
        self.glyph = glyph
        self.text = text
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        glyph = try c.value(.glyph, or: "continue")
        text = try c.value(.text, or: BannerText())
    }
}

struct NavBannerState: Decodable, Equatable {
    var glyph: String
    var chained: String?
    var countdownM: Int?
    var approximate: Bool
    var primary: BannerText
    var lookahead: NavLookahead?
    var tone: String
    var anchors: [String?]
    var anchorJa: String?

    enum CodingKeys: String, CodingKey {
        case glyph, chained, countdownM, approximate, primary, lookahead, tone, anchors, anchorJa
    }

    init(
        glyph: String = "continue",
        chained: String? = nil,
        countdownM: Int? = nil,
        approximate: Bool = false,
        primary: BannerText = BannerText(),
        lookahead: NavLookahead? = nil,
        tone: String = "route",
        anchors: [String?] = [],
        anchorJa: String? = nil
    ) {
        self.glyph = glyph
        self.chained = chained
        self.countdownM = countdownM
        self.approximate = approximate
        self.primary = primary
        self.lookahead = lookahead
        self.tone = tone
        self.anchors = anchors
        self.anchorJa = anchorJa
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        glyph = try c.value(.glyph, or: "continue")
        chained = try c.decodeIfPresent(String.self, forKey: .chained)
        countdownM = try c.decodeIfPresent(Int.self, forKey: .countdownM)
        approximate = try c.value(.approximate, or: false)
        primary = try c.value(.primary, or: BannerText())
        lookahead = try c.decodeIfPresent(NavLookahead.self, forKey: .lookahead)
        tone = try c.value(.tone, or: "route")
        anchors = try c.value(.anchors, or: [])
        anchorJa = try c.decodeIfPresent(String.self, forKey: .anchorJa)
    }
}

struct StripSegment: Decodable, Equatable {
    var levelId: String
    var shortName: String
    var share: Double
    var connector: String?

    enum CodingKeys: String, CodingKey { case levelId, shortName, share, connector }

    init(levelId: String = "", shortName: String = "", share: Double = 1.0, connector: String? = nil) {
        self.levelId = levelId
        self.shortName = shortName
        self.share = share
        self.connector = connector
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        levelId = try c.value(.levelId, or: "")
        shortName = try c.value(.shortName, or: "")
        share = try c.value(.share, or: 1.0)
        connector = try c.decodeIfPresent(String.self, forKey: .connector)
    }
}

struct NavHudState: Decodable, Equatable {
    var remainingM: Double
    var remainingS: Double
    var progress: Double
    var floorChangesLeft: Int
    var strip: [StripSegment]
    var stripAt: Double

    enum CodingKeys: String, CodingKey { case remainingM, remainingS, progress, floorChangesLeft, strip, stripAt }

    init(
        remainingM: Double = 0,
        remainingS: Double = 0,
        progress: Double = 0,
        floorChangesLeft: Int = 0,
        strip: [StripSegment] = [],
        stripAt: Double = 0
    ) {
        self.remainingM = remainingM
        self.remainingS = remainingS
        self.progress = progress
        self.floorChangesLeft = floorChangesLeft
        self.strip = strip
        self.stripAt = stripAt
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        remainingM = try c.value(.remainingM, or: 0)
        remainingS = try c.value(.remainingS, or: 0)
        progress = try c.value(.progress, or: 0)
        floorChangesLeft = try c.value(.floorChangesLeft, or: 0)
        strip = try c.value(.strip, or: [])
        stripAt = try c.value(.stripAt, or: 0)
    }
}

struct DoorHint: Decodable, Equatable {
    var entry: String?
    var exit: String?

    enum CodingKeys: String, CodingKey { case entry, exit }

    init(entry: String? = nil, exit: String? = nil) {
        self.entry = entry
        self.exit = exit
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        entry = try c.decodeIfPresent(String.self, forKey: .entry)
        exit = try c.decodeIfPresent(String.self, forKey: .exit)
    }
}

struct EscalatorBank: Decodable, Equatable {
    var index: Int
    var count: Int

    enum CodingKeys: String, CodingKey { case index, count }

    init(index: Int = 0, count: Int = 0) {
        self.index = index
        self.count = count
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        index = try c.value(.index, or: 0)
        count = try c.value(.count, or: 0)
    }
}

struct TransitionState: Decodable, Equatable {
    var transitionIndex: Int
    var assetId: String?
    var kind: String
    var direction: String
    var from: LevelRef
    var to: LevelRef
    var stage: String
    var rideFraction: Double
    var flightCount: Int
    var observedStop: LevelRef?
    var exitTurnDeg: Double?
    var door: DoorHint?
    var stops: [String]
    var bank: EscalatorBank?
    var standSide: String?

    enum CodingKeys: String, CodingKey {
        case transitionIndex, assetId, kind, direction, from, to, stage, rideFraction, flightCount, observedStop, exitTurnDeg, door, stops, bank, standSide
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        transitionIndex = try c.value(.transitionIndex, or: 0)
        assetId = try c.decodeIfPresent(String.self, forKey: .assetId)
        kind = try c.value(.kind, or: "other")
        direction = try c.value(.direction, or: "up")
        from = try c.value(.from, or: LevelRef())
        to = try c.value(.to, or: LevelRef())
        stage = try c.value(.stage, or: "approach")
        rideFraction = try c.value(.rideFraction, or: 0)
        flightCount = try c.value(.flightCount, or: 1)
        observedStop = try c.decodeIfPresent(LevelRef.self, forKey: .observedStop)
        exitTurnDeg = try c.decodeIfPresent(Double.self, forKey: .exitTurnDeg)
        door = try c.decodeIfPresent(DoorHint.self, forKey: .door)
        stops = try c.value(.stops, or: [])
        bank = try c.decodeIfPresent(EscalatorBank.self, forKey: .bank)
        standSide = try c.decodeIfPresent(String.self, forKey: .standSide)
    }
}

struct NavPrompt: Decodable, Equatable {
    var kind: String
    var deltaS: Double
    var deltaM: Double
    var newDurationS: Double
    var newDistanceM: Double
    var fareGateChange: Bool
    var observed: LevelRef?
    var expected: LevelRef?
    var waitedS: Int

    enum CodingKeys: String, CodingKey {
        case kind, deltaS, deltaM, newDurationS, newDistanceM, fareGateChange, observed, expected, waitedS
    }

    init(
        kind: String,
        deltaS: Double = 0,
        deltaM: Double = 0,
        newDurationS: Double = 0,
        newDistanceM: Double = 0,
        fareGateChange: Bool = false,
        observed: LevelRef? = nil,
        expected: LevelRef? = nil,
        waitedS: Int = 0
    ) {
        self.kind = kind
        self.deltaS = deltaS
        self.deltaM = deltaM
        self.newDurationS = newDurationS
        self.newDistanceM = newDistanceM
        self.fareGateChange = fareGateChange
        self.observed = observed
        self.expected = expected
        self.waitedS = waitedS
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        kind = try c.value(.kind, or: "")
        deltaS = try c.value(.deltaS, or: 0)
        deltaM = try c.value(.deltaM, or: 0)
        newDurationS = try c.value(.newDurationS, or: 0)
        newDistanceM = try c.value(.newDistanceM, or: 0)
        fareGateChange = try c.value(.fareGateChange, or: false)
        observed = try c.decodeIfPresent(LevelRef.self, forKey: .observed)
        expected = try c.decodeIfPresent(LevelRef.self, forKey: .expected)
        waitedS = try c.value(.waitedS, or: 0)
    }
}

struct NavArrival: Decodable, Equatable {
    var arrived: Bool
    var level: LevelRef
    var distanceM: Double
    var floorChanges: Int
    var side: String?

    enum CodingKeys: String, CodingKey { case arrived, level, distanceM, floorChanges, side }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        arrived = try c.value(.arrived, or: false)
        level = try c.value(.level, or: LevelRef())
        distanceM = try c.value(.distanceM, or: 0)
        floorChanges = try c.value(.floorChanges, or: 0)
        side = try c.decodeIfPresent(String.self, forKey: .side)
    }
}

struct NavCue: Decodable, Equatable {
    var cueSeq: Int64
    var kind: String
    var stepIndex: Int?
    var haptic: String?
    var spoken: BannerText?
    var voiceLevel: String
    var expiresAtM: Double?
    var timestampMs: Int64

    enum CodingKeys: String, CodingKey { case cueSeq, kind, stepIndex, haptic, spoken, voiceLevel, expiresAtM, timestampMs }

    init(
        cueSeq: Int64 = 0, kind: String = "", stepIndex: Int? = nil,
        haptic: String? = nil, spoken: BannerText? = nil,
        voiceLevel: String = "alerts", expiresAtM: Double? = nil, timestampMs: Int64 = 0
    ) {
        self.cueSeq = cueSeq; self.kind = kind; self.stepIndex = stepIndex
        self.haptic = haptic; self.spoken = spoken; self.voiceLevel = voiceLevel
        self.expiresAtM = expiresAtM; self.timestampMs = timestampMs
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        cueSeq = try c.value(.cueSeq, or: 0)
        kind = try c.value(.kind, or: "")
        stepIndex = try c.decodeIfPresent(Int.self, forKey: .stepIndex)
        haptic = try c.decodeIfPresent(String.self, forKey: .haptic)
        spoken = try c.decodeIfPresent(BannerText.self, forKey: .spoken)
        voiceLevel = try c.value(.voiceLevel, or: "alerts")
        expiresAtM = try c.decodeIfPresent(Double.self, forKey: .expiresAtM)
        timestampMs = try c.value(.timestampMs, or: 0)
    }
}

struct NavState: Decodable, Equatable {
    var seq: Int64
    var fence: NavFence
    var mode: String
    var phase: TripPhase
    var confidence: String
    var banner: NavBannerState
    var hud: NavHudState
    var transition: TransitionState?
    var prompt: NavPrompt?
    var arrival: NavArrival?
    var cues: [NavCue]
    var undoEndUntilMs: Int64?
    var stepIndex: Int
    var stepCount: Int
    var progressM: Double
    var locale: String
    var voice: String

    enum CodingKeys: String, CodingKey {
        case seq, fence, mode, phase, confidence, banner, hud, transition, prompt, arrival, cues, undoEndUntilMs, stepIndex, stepCount, progressM, locale, voice
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        seq = try c.value(.seq, or: 0)
        fence = try c.value(.fence, or: NavFence())
        mode = try c.value(.mode, or: "live")
        phase = try c.value(.phase, or: TripPhase())
        confidence = try c.value(.confidence, or: "high")
        banner = try c.value(.banner, or: NavBannerState())
        hud = try c.value(.hud, or: NavHudState())
        transition = try c.decodeIfPresent(TransitionState.self, forKey: .transition)
        prompt = try c.decodeIfPresent(NavPrompt.self, forKey: .prompt)
        arrival = try c.decodeIfPresent(NavArrival.self, forKey: .arrival)
        cues = try c.value(.cues, or: [])
        undoEndUntilMs = try c.decodeIfPresent(Int64.self, forKey: .undoEndUntilMs)
        stepIndex = try c.value(.stepIndex, or: 0)
        stepCount = try c.value(.stepCount, or: 0)
        progressM = try c.value(.progressM, or: 0)
        locale = try c.value(.locale, or: "ja")
        voice = try c.value(.voice, or: "mute")
    }
}

struct NavResponse: Decodable {
    var nav: NavState?
    var outcome: String?
    var guidance: Guidance?
    /// Bumped by the core on every route replacement; the reply that made one carries `guidance`.
    var routeRevision: Int64?

    enum CodingKeys: String, CodingKey { case nav, outcome, guidance, routeRevision }

    init(nav: NavState? = nil, outcome: String? = nil, guidance: Guidance? = nil, routeRevision: Int64? = nil) {
        self.nav = nav
        self.outcome = outcome
        self.guidance = guidance
        self.routeRevision = routeRevision
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        nav = try c.decodeIfPresent(NavState.self, forKey: .nav)
        outcome = try c.decodeIfPresent(String.self, forKey: .outcome)
        guidance = try c.decodeIfPresent(Guidance.self, forKey: .guidance)
        routeRevision = try c.decodeIfPresent(Int64.self, forKey: .routeRevision)
    }

    /// `nav.start` found the preview stale and no route is left under the trip's constraints.
    var refused: Bool { outcome != nil && outcome != "route" }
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
    var logo: String?

    /// A building's name around the station: centred on its point, with no POI dot.
    var isBuilding: Bool { kind == "building" }

    enum CodingKeys: String, CodingKey { case labelId, kind, floor, levelId, tier, name, poiId, category, stanaviIcon, logo }

    init(
        labelId: Int,
        kind: String = "poi",
        floor: Int = 0,
        levelId: String? = nil,
        tier: Int = 2,
        name: L10n? = nil,
        poiId: String? = nil,
        category: String? = nil,
        stanaviIcon: String? = nil,
        logo: String? = nil
    ) {
        self.labelId = labelId
        self.kind = kind
        self.floor = floor
        self.levelId = levelId
        self.tier = tier
        self.name = name
        self.poiId = poiId
        self.category = category
        self.stanaviIcon = stanaviIcon
        self.logo = logo
    }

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
        logo = try c.decodeIfPresent(String.self, forKey: .logo)
    }
}

struct LabelCatalog: Decodable {
    var packageGeneration: UInt64
    var labels: [LabelInfo]

    enum CodingKeys: String, CodingKey { case packageGeneration, labels }

    init(packageGeneration: UInt64 = 0, labels: [LabelInfo] = []) {
        self.packageGeneration = packageGeneration
        self.labels = labels
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        packageGeneration = try c.value(.packageGeneration, or: 0)
        labels = try c.value(.labels, or: [])
    }
}

/// A building logo payload returned by `map.label_logo`.
struct LabelLogo: Decodable, Equatable {
    var path: String
    var mime: String
    var base64: String

    enum CodingKeys: String, CodingKey { case path, mime, base64 }

    init(path: String = "", mime: String = "", base64: String = "") {
        self.path = path
        self.mime = mime
        self.base64 = base64
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        path = try c.value(.path, or: "")
        mime = try c.value(.mime, or: "")
        base64 = try c.value(.base64, or: "")
    }
}

struct LabelLogoReply: Decodable, Equatable {
    var logo: LabelLogo?

    enum CodingKeys: String, CodingKey { case logo }

    init(logo: LabelLogo? = nil) {
        self.logo = logo
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        logo = try c.decodeIfPresent(LabelLogo.self, forKey: .logo)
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

/// One served or pass-through floor in a `map.set_pip` response (PR-F19).
struct PipStop: Decodable, Equatable {
    var levelId: String
    var shortName: String
    /// The storey's IMDF ordinal.
    var ordinal: Int
    var isStop: Bool
    /// Compass bearing of the cab door used at this stop, when authored.
    var doorBearingDeg: Double?

    enum CodingKeys: String, CodingKey { case levelId, shortName, ordinal, isStop, doorBearingDeg }

    init(levelId: String = "", shortName: String = "", ordinal: Int = 0, isStop: Bool = true, doorBearingDeg: Double? = nil) {
        self.levelId = levelId
        self.shortName = shortName
        self.ordinal = ordinal
        self.isStop = isStop
        self.doorBearingDeg = doorBearingDeg
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        levelId = try c.value(.levelId, or: "")
        shortName = try c.value(.shortName, or: "")
        ordinal = try c.value(.ordinal, or: 0)
        isStop = try c.value(.isStop, or: true)
        doorBearingDeg = try c.decodeIfPresent(Double.self, forKey: .doorBearingDeg)
    }
}

/// Result of `map.set_pip` (PR-F19).
struct PipResponse: Decodable, Equatable {
    var active: Bool
    var ready: Bool
    var kind: String?
    var transitionIndex: Int?
    /// IMDF level ids the transition leaves and reaches.
    var fromLevel: String?
    var toLevel: String?
    var stops: [PipStop]
    var boardDoorDeg: Double?
    var exitDoorDeg: Double?

    enum CodingKeys: String, CodingKey {
        case active, ready, kind, transitionIndex, fromLevel, toLevel, stops, boardDoorDeg, exitDoorDeg
    }

    init(
        active: Bool = false,
        ready: Bool = false,
        kind: String? = nil,
        transitionIndex: Int? = nil,
        fromLevel: String? = nil,
        toLevel: String? = nil,
        stops: [PipStop] = [],
        boardDoorDeg: Double? = nil,
        exitDoorDeg: Double? = nil
    ) {
        self.active = active
        self.ready = ready
        self.kind = kind
        self.transitionIndex = transitionIndex
        self.fromLevel = fromLevel
        self.toLevel = toLevel
        self.stops = stops
        self.boardDoorDeg = boardDoorDeg
        self.exitDoorDeg = exitDoorDeg
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        active = try c.value(.active, or: false)
        ready = try c.value(.ready, or: false)
        kind = try c.decodeIfPresent(String.self, forKey: .kind)
        transitionIndex = try c.decodeIfPresent(Int.self, forKey: .transitionIndex)
        fromLevel = try c.decodeIfPresent(String.self, forKey: .fromLevel)
        toLevel = try c.decodeIfPresent(String.self, forKey: .toLevel)
        stops = try c.value(.stops, or: [])
        boardDoorDeg = try c.decodeIfPresent(Double.self, forKey: .boardDoorDeg)
        exitDoorDeg = try c.decodeIfPresent(Double.self, forKey: .exitDoorDeg)
    }
}
