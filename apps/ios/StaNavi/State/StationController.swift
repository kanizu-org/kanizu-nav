import Foundation
import Observation

/// Three explicit positioning honesty states:
/// - `.none`: no position fix; hide walking times, sort by name, ask for start point.
/// - `.ambiguous`: approximate / low confidence / unconfirmed floor or `zone_ambiguous`.
/// - `.locked`: confident, floor-locked position.
enum PositionStatus: Equatable {
    case none
    case ambiguous
    case locked

    static let approximateAccuracyM = 8.0
    static let lowFloorConfidence = 0.65

    static func of(_ here: Estimate?) -> PositionStatus {
        guard let here else { return .none }
        if here.zoneAmbiguous
            || !here.floorLocked
            || here.accuracyM > approximateAccuracyM
            || here.floorConfidence < lowFloorConfidence {
            return .ambiguous
        }
        return .locked
    }
}

enum RouteProfile: String, CaseIterable, Hashable {
    case fastest = "fastest"
    case shortest = "shortest"
    case stepFree = "step_free"

    var label: L10n {
        switch self {
        case .fastest: return Str.fastest
        case .shortest: return Str.shortest
        case .stepFree: return Str.stepFree
        }
    }
}

/// A coordinate chosen directly on the map, in package-frame metres on a level.
struct PickedPoint: Equatable, Hashable {
    var x: Double
    var y: Double
    var levelId: String
    var floorShortName: String? = nil
    var label: String? = nil
    var savedSpotId: String? = nil
}

/// One end of a route: the traveller's current location, a station POI, or a map-picked point.
enum RouteEndpoint: Equatable, Hashable {
    case currentLocation
    case place(Poi)
    case picked(PickedPoint)

    func label(_ lang: Lang, floorName: (String?) -> String = { _ in "—" }) -> String {
        switch self {
        case .currentLocation:
            return Str.here.get(lang)
        case .place(let poi):
            return poi.name.get(lang)
        case .picked(let point):
            if let custom = point.label, !custom.isBlank {
                return custom
            }
            let resolved: String?
            if let short = point.floorShortName, !short.isBlank {
                resolved = short
            } else {
                let fallback = floorName(point.levelId)
                resolved = (!fallback.isBlank && fallback != "—") ? fallback : nil
            }
            if let floor = resolved {
                return "\(Str.pickedPoint.get(lang)) · \(floor)"
            }
            return Str.pickedPoint.get(lang)
        }
    }

    func l10n(floorName: (String?) -> String = { _ in "—" }) -> L10n {
        switch self {
        case .currentLocation:
            return Str.here
        case .place(let poi):
            return poi.name
        case .picked:
            return L10n(
                label(.ja, floorName: floorName),
                label(.en, floorName: floorName),
                zhHant: label(.zhHant, floorName: floorName),
                zhHans: label(.zhHans, floorName: floorName),
                ko: label(.ko, floorName: floorName)
            )
        }
    }

    func isSamePlace(as other: RouteEndpoint) -> Bool {
        switch (self, other) {
        case (.currentLocation, .currentLocation):
            return true
        case (.place(let lhs), .place(let rhs)):
            return lhs.poiId == rhs.poiId
        case (.picked(let lhs), .picked(let rhs)):
            return lhs.levelId == rhs.levelId && hypot(lhs.x - rhs.x, lhs.y - rhs.y) < 0.5
        default:
            return false
        }
    }
}

enum RouteEndpointSlot: Equatable, Hashable {
    case origin
    case destination
}

/// What a shell-drawn map marker stands for; the raw value is its `map.set_markers` class.
enum MarkerKind: String, Equatable {
    case designatedPoint = "designated_point"
    case transitionNext = "transition_next"
    case transitionBack = "transition_back"
    case savedSpot = "saved_spot"
}

/// A marker the shell draws over the map: the core projects it each frame (`KNZ_LABEL_MARKER`
/// records keyed by `id`) and the shell draws `kind` there. `floorName` is the storey a
/// floor-change bubble leads to.
struct MapMarker: Equatable {
    var id: Int
    var kind: MarkerKind
    var levelId: String
    var eastM: Double
    var northM: Double
    var floorName: String? = nil
    var spotId: String? = nil
    var label: String? = nil
}

enum SearchPurpose: Equatable {
    case browse
    case pickEndpoint(slot: RouteEndpointSlot, returnTo: RoutePreview)
}

/// All profiles planned as previews; `profile`'s is the session's active route, drawn on the map.
struct RoutePreview: Equatable {
    var origin: RouteEndpoint
    var destination: RouteEndpoint
    var profile: RouteProfile
    var preferIndoor = false
    var options: [RouteProfile: RoutePlan] = [:]
    /// The levels the active route is walked on (`map.route_floors`), in order.
    var floors: [RouteFloor] = []
    /// The leg the 2D plan is paged to; nil for the whole route.
    var leg: Int?
    /// True when an end of the route is the current location and there is no position fix to stand for it.
    var needsOrigin = false

    var sameEndpoints: Bool { !needsOrigin && origin.isSamePlace(as: destination) }
    var selected: RoutePlan? { (sameEndpoints || needsOrigin) ? nil : options[profile] }
}

struct Navigation: Equatable {
    var destination: RouteEndpoint
    var profile: RouteProfile
    var plan: RoutePlan
    var walk: DemoWalk
    var progress: RouteProgress?
    var nav: NavState?
    var preferIndoor = false
    var optionsOpen = false
    /// Heading-up camera on the traveller; false while the whole route is shown or the user moved the map.
    var following = true
    /// True while the user manually inspects another floor during active nav (`ManualPeek`), locking the viewed floor until Recenter/Locate.
    var manualPeek = false
    /// The followed camera turns with the walking direction; the Compass keeps following but holds north up.
    var headingUp = true
    /// Route origin captured at start so 5 s Undo can rebuild the trip cleanly.
    var origin: RouteEndpoint = .currentLocation
    /// Concrete starting coordinates captured at trip start so Demo Walk Undo re-plans the full route rather than from mid-route `here`.
    var resolvedOrigin: RouteEndpoint = .currentLocation
    /// What the active route cannot vouch for, refreshed while the trip is open (`route.warnings`).
    var warnings = RouteWarnings()
    /// The core's `route_revision` that `plan.guidance` belongs to.
    var routeRevision: Int64?

    var arrived: Bool { nav?.phase.isArrived == true || walk.arrived }
}

enum PaidFilter: String, CaseIterable, Hashable {
    case all = "all"
    case free = "free"
    case paid = "paid"
}

struct ResultFilter: Equatable, Hashable {
    var thisFloor = false
    var paid: PaidFilter = .all
    var accessibleOnly = false
    /// Only places whose sideloaded content carries this service badge.
    var badge: ContentBadge?

    var isActive: Bool { thisFloor || paid != .all || accessibleOnly || badge != nil }
}

/// Active category or submitted keyword results shown on the map and in the results sheet.
struct ResultSetState: Equatable {
    var title: L10n
    var categoryId: String?
    var iconId: String?
    var query: String?
    var results: [Poi]
    var filter: ResultFilter = ResultFilter()
    var recovery: SearchRecovery?
}

/// Where the traveller is in the app's flow; each phase owns the bottom sheet.
enum Phase: Equatable {
    case browse
    case search(query: String, results: [Poi], purpose: SearchPurpose)
    case results(ResultSetState)
    /// Device-local saved places for the active station (PR-F11).
    case mySpots
    case detail(Poi)
    /// A spot tapped on an empty stretch of floor (指定した場所): a pin, with directions to or from it.
    case designated(PickedPoint)
    case preview(RoutePreview)
    case pickOnMap(slot: RouteEndpointSlot, returnTo: RoutePreview)
    case navigating(Navigation)

    var navigation: Navigation? {
        if case .navigating(let navigation) = self { return navigation }
        return nil
    }

    var preview: RoutePreview? {
        if case .preview(let preview) = self { return preview }
        return nil
    }

    var results: ResultSetState? {
        if case .results(let res) = self { return res }
        return nil
    }

    var mapPick: (slot: RouteEndpointSlot, returnTo: RoutePreview)? {
        if case .pickOnMap(let slot, let returnTo) = self { return (slot, returnTo) }
        return nil
    }
}

enum ToastAction: Equatable {
    case undoEndNav
    case openSettings
}

struct Toast: Equatable {
    var id: Int
    var text: L10n
    var actionLabel: L10n? = nil
    var action: ToastAction? = nil
    var durationMs: Int = 2200
}

struct UiState: Equatable {
    var lang: Lang = .ja
    var station: PackageInfo?
    var pois: [Poi] = []
    /// Data-driven quick-chips with `count > 0` in the active package.
    var categories: [CategoryChip] = []
    /// Full category list with `count > 0` in the active package.
    var allCategories: [CategoryChip] = []
    /// True when the active package has paid/free fare zones.
    var hasZones = false
    var phase: Phase = .browse
    /// The traveller's position as the session last reported it.
    var here: Estimate?
    /// The first exit: where the demo traveller starts, and where a live map first looks.
    var homePoiId: String?
    var preferIndoor = false
    var autoWalk = true
    /// Opt-in developer toggle: show demo playback scrubber & step controls in the nav HUD (OFF by default).
    var showDemoControls = false
    var walkSpeed = 1.0
    /// The next map tap moves the traveller instead of selecting.
    var teleportArmed = false
    var toast: Toast?
    /// The markers the shell draws over the map, as last handed to `map.set_markers`.
    var markers: [MapMarker] = []
    /// What 3D shows around the active storey: the storey alone (the default) or "All floors".
    var cutawayMode: CutawayMode = .singleFloor
    /// The spread "All floors" was asked for; the map draws it within `FloorRailModel.explodeMax`.
    var explode = FloorRailModel.defaultExplode
    /// Voice guidance preference persisted in `UserDefaults`.
    var voicePref: VoicePreference = .auto
    /// Master haptic feedback toggle persisted in `UserDefaults`.
    var hapticsEnabled = true
    /// Optional light tick on Prepare cues persisted in `UserDefaults`.
    var prepareHaptics = false
    /// Live hardware sensor collection toggle persisted in `UserDefaults` (default `false` so Demo Walk stays deterministic).
    var liveSensorsEnabled = false
    /// Opt-in debug `.knztrip` recording toggle persisted in `UserDefaults`.
    var tripRecordingEnabled = false
    /// Persisted flag unlocked by 5-tapping App Version in Release builds (visible automatically in Debug).
    var fieldToolsUnlocked = false
    /// Opt-in Field Trace JSONL recording state (never persisted; always OFF on cold launch).
    var fieldTraceRecording = false
    /// Monotonic timestamp (`systemUptime * 1000`) when active field trace started, for `REC MM:SS.t`.
    var fieldTraceStartedMonotonicMs: Int64? = nil
    /// Count of manual checkpoints marked during the active field trace (0 when stopped).
    var fieldTraceMarkCount = 0
    /// Path of the most recently finished field trace `.jsonl` file for re-export from Settings.
    var lastFieldTracePath: String? = nil
    /// One-shot path queued to open the native Share Sheet when a field trace finishes.
    var pendingFieldTraceSharePath: String? = nil
    /// True while the Fix Location modal sheet is open.
    var fixSheetOpen = false
    /// Effort-ordered quick picks (`position.quick_picks`) shown in the Fix Sheet.
    var quickPicks: [QuickPick] = []
    /// Bumps every time Rust emits `estimate.relocated == true` so the map puck fades in cleanly.
    var relocatedSeq = 0
    /// Latest camera azimuth in radians (0 = north-up in 2D, -0.42 in 3D).
    var cameraAzimuthRad = 0.0
    /// Action-choice dialog opened when Locate is tapped with no position fix.
    var noPositionDialogOpen = false
    /// Action-choice dialog for Inside / Outside fare-gate disambiguation.
    var zoneDialogOpen = false
    /// Confirmation dialog before deliberately dropping the position fix ("Clear location").
    var clearPositionConfirmOpen = false
    /// Resolved device-local saved places for the active station (PR-F11).
    var mySpots: [ResolvedMySpot] = []
    /// Rich place content from the station's sidecar, joined by `poi_id`; empty without one.
    var placeContent = PlaceContent()

    var canUseCurrentLocation: Bool { here != nil }
    /// Without live sensors the traveller is simulated: the demo walk and its start point move them.
    var isDemo: Bool { !liveSensorsEnabled }
    var positionStatus: PositionStatus { PositionStatus.of(here) }
}

/// The app's state machine over one session and one map. Everything it does
/// goes through two `JSONCaller`s, so it runs against fakes in unit tests.
/// Call it from one thread (the main thread); session calls take well under
/// the 5 ms the core is held to.
///
/// The map draws nothing new once it settles until asked, so every map call
/// and every session call the map mirrors (the route, the traveller) ends in
/// `requestRender`: see `mapCall` and `mirrored`.
@Observable
final class StationController: SensorCollectorDelegate {
    private(set) var state = UiState()

    /// The map of this session, once it exists; calls on it are best-effort (a missing map draws nothing).
    @ObservationIgnored var map: JSONCaller?

    /// Metres across the view's height while following: a few shopfronts either side.
    static let followSpanM = 48.0
    /// Comfortable browse span (metres) eased to on arrival exit.
    static let arrivalExitSpanM = 64.0
    /// Smooth exit-to-browse camera ease duration (ms) when leaving an arrived trip.
    static let arrivalExitDurationMs = 800.0
    /// Minimum interval (seconds) between routine HUD/progress `@Observable` publishes during 60 Hz Demo Walk.
    static let hudPublishIntervalS = 0.2
    /// Heartbeat interval (seconds) for time-driven `nav.tick` updates while paused or stationary.
    static let navTickIntervalS = 0.25
    /// How often an open trip reads its route warnings again, so outage data going stale shows up.
    static let warningsRefreshIntervalS = 5.0

    private let session: JSONCaller
    private let requestRender: () -> Void
    private let now: () -> Int64
    private let defaults: UserDefaults
    private let onSpeak: (String, String) -> Void
    private let onCancelSpeech: () -> Void
    private let onHaptic: (String) -> Void
    private let isHeadphonesConnected: () -> Bool
    private let isScreenReaderActive: () -> Bool
    private let onAnnounce: (String, String, AnnouncePriority) -> Void
    private let sessionQueue: SessionQueue?
    private let sensorCollector: (any SensorCollecting)?
    private let tripRecorder: (any TripRecording)?
    private let fieldTraceRecorder: (any FieldTraceRecording)?
    private let mySpotsStore: MySpotStore
    private let cueDispatcher = CueDispatcher()
    @ObservationIgnored private let versionTapUnlocker = VersionTapUnlocker()
    @ObservationIgnored private var clock: Int64 = 0
    @ObservationIgnored private var toastId = 0
    @ObservationIgnored private var followedLevel: String?
    /// The user moved the map by hand since the previewed route was last framed: a new viewport leaves their view alone.
    @ObservationIgnored private var previewMoved = false
    /// The map's view mode, as this controller last set it: a new map starts in plan.
    @ObservationIgnored private var threeD = false
    /// The markers last handed to the map.
    @ObservationIgnored private var sentMarkers: [MapMarker] = []
    /// The result-set POI IDs last handed to `map.set_result_set`.
    @ObservationIgnored private var sentResultSet: [String] = []
    /// One-level back stack: the result set a `.detail` sheet was opened from.
    @ObservationIgnored private var returnToResults: ResultSetState?
    /// One-level back stack: true when `.detail` or `.designated` was opened from `.mySpots`.
    @ObservationIgnored private var returnToMySpots = false
    /// High-frequency Demo Walk state kept outside `@Observable state` so 60 Hz display-link ticks
    /// drive `position.scrub` + `map.fly_to` smoothly without invalidating SwiftUI 120x/sec.
    /// `state` is published atomically at ~5 Hz or immediately on step/banner/floor/phase changes.
    @ObservationIgnored private var liveWalk: DemoWalk?
    @ObservationIgnored private var liveHere: Estimate?
    @ObservationIgnored private var liveProgress: RouteProgress?
    @ObservationIgnored private var liveNav: NavState?
    @ObservationIgnored private var hudPublishAccumS: Double = 0
    @ObservationIgnored private var navTickAccumS: Double = 0
    /// The position fix was made up by the demo (the start point, or the walk along the route),
    /// not given by the traveller or the sensors: live mode must not take it as where they are.
    @ObservationIgnored private var hereIsSynthetic = false
    @ObservationIgnored private var reducedAccuracyHintShown = false

    private struct EndedNavSnapshot {
        var navigation: Navigation
        var walk: DemoWalk
        var here: Estimate?
        var progress: RouteProgress?
        var nav: NavState?
    }
    @ObservationIgnored private var endedNavSnapshot: EndedNavSnapshot?

    /// The ids of the shell's markers.
    /// Default 3D azimuth in `knz_scene::camera::AZIMUTH_3D`.
    static let restAzimuth3D = -0.42
    /// Minimum bearing offset (rad) before the Compass reset button appears.
    static let compassThresholdRad = 0.05
    /// Default status toast display duration (ms).
    static let defaultToastDurationMs = 2200
    /// Extended toast display duration (ms) for actionable Undo / Settings toasts.
    static let undoToastDurationMs = 5000

    static func wrapAngleRad(_ angle: Double) -> Double {
        var a = angle
        while a > .pi { a -= 2.0 * .pi }
        while a < -.pi { a += 2.0 * .pi }
        return a
    }

    static func isCompassVisible(azimuthRad: Double, is3D: Bool) -> Bool {
        guard azimuthRad.isFinite else { return false }
        let rest = is3D ? restAzimuth3D : 0.0
        return abs(wrapAngleRad(azimuthRad - rest)) > compassThresholdRad
    }

    static let markerDesignated = 1
    static let markerNext = 2
    static let markerBack = 3
    static let markerSavedSpotBase = 100

    private static let keyVoicePref = "knz.voicePref"
    private static let keyHapticsEnabled = "knz.hapticsEnabled"
    private static let keyPrepareHaptics = "knz.prepareHaptics"
    private static let keyLiveSensorsEnabled = "knz.liveSensorsEnabled"
    private static let keyTripRecordingEnabled = "knz.tripRecordingEnabled"
    private static let keyShowDemoControls = "knz.showDemoControls"
    private static let keyFieldToolsUnlocked = "knz.fieldToolsUnlocked"

    init(
        session: JSONCaller,
        requestRender: @escaping () -> Void = {},
        now: @escaping () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1000) },
        defaults: UserDefaults = .standard,
        onSpeak: @escaping (String, String) -> Void = { _, _ in },
        onCancelSpeech: @escaping () -> Void = {},
        onHaptic: @escaping (String) -> Void = { _ in },
        isHeadphonesConnected: @escaping () -> Bool = { false },
        isScreenReaderActive: @escaping () -> Bool = { false },
        onAnnounce: @escaping (String, String, AnnouncePriority) -> Void = { _, _, _ in },
        sessionQueue: SessionQueue? = nil,
        sensorCollector: (any SensorCollecting)? = nil,
        tripRecorder: (any TripRecording)? = nil,
        fieldTraceRecorder: (any FieldTraceRecording)? = nil,
        mySpotsStore: MySpotStore = MySpotStore(persistence: InMemoryMySpotPersistence())
    ) {
        self.session = session
        self.requestRender = requestRender
        self.now = now
        self.defaults = defaults
        self.onSpeak = onSpeak
        self.onCancelSpeech = onCancelSpeech
        self.onHaptic = onHaptic
        self.isHeadphonesConnected = isHeadphonesConnected
        self.isScreenReaderActive = isScreenReaderActive
        self.onAnnounce = onAnnounce
        self.sessionQueue = sessionQueue
        self.sensorCollector = sensorCollector
        self.tripRecorder = tripRecorder
        self.fieldTraceRecorder = fieldTraceRecorder
        self.mySpotsStore = mySpotsStore

        if let raw = defaults.string(forKey: Self.keyVoicePref),
           let saved = VoicePreference(rawValue: raw) {
            state.voicePref = saved
        }
        if defaults.object(forKey: Self.keyHapticsEnabled) != nil {
            state.hapticsEnabled = defaults.bool(forKey: Self.keyHapticsEnabled)
        }
        if defaults.object(forKey: Self.keyPrepareHaptics) != nil {
            state.prepareHaptics = defaults.bool(forKey: Self.keyPrepareHaptics)
        }
        if defaults.object(forKey: Self.keyLiveSensorsEnabled) != nil {
            state.liveSensorsEnabled = defaults.bool(forKey: Self.keyLiveSensorsEnabled)
        }
        if defaults.object(forKey: Self.keyTripRecordingEnabled) != nil {
            state.tripRecordingEnabled = defaults.bool(forKey: Self.keyTripRecordingEnabled)
        }
        if defaults.object(forKey: Self.keyShowDemoControls) != nil {
            state.showDemoControls = defaults.bool(forKey: Self.keyShowDemoControls)
        }
        if defaults.object(forKey: Self.keyFieldToolsUnlocked) != nil {
            state.fieldToolsUnlocked = defaults.bool(forKey: Self.keyFieldToolsUnlocked)
        }
        state.lastFieldTracePath = fieldTraceRecorder?.lastFinishedPath
        self.sensorCollector?.delegate = self
    }

    var isHeadphonesConnectedNow: Bool { isHeadphonesConnected() }

    /// Timestamps for positioning inputs: the wall clock, but never going backwards.
    private func timestamp() -> Int64 {
        clock = max(now(), clock + 1)
        return clock
    }

    // MARK: Place content (sidecar)

    /// Loads the sidecar at `path` beside the open package (`content.load_sidecar`); a bad one
    /// leaves whatever was loaded before. With `announce`, a toast says how it went.
    @discardableResult
    func loadSidecar(path: String, announce: Bool = true) -> Bool {
        let payload: [String: Any] = ["path": path, "lang": state.lang.code]
        guard let summary = try? KnzJSON.decode(ContentSummary.self, session.call("content.load_sidecar", KnzJSON.encode(payload))) else {
            if announce { toast(PlaceContentStrings.failed) }
            return false
        }
        state.placeContent = PlaceContent.of(summary)
        refreshResults()
        if announce { toast(PlaceContentStrings.loaded(summary.matched)) }
        return true
    }

    /// Says a sidecar could not be read before it reached the core (a file the picker could not copy).
    func loadSidecarFailed() {
        toast(PlaceContentStrings.failed)
    }

    /// Drops the sidecar: every place goes back to what the package says of it.
    func clearSidecar() {
        _ = try? session.call("content.clear_sidecar", "")
        state.placeContent = PlaceContent()
        refreshResults()
    }

    /// The hero photo of `poiId` as stored in the sidecar (encoded), or nil when it has none.
    /// Safe off the main thread: it reads only the session, which serialises its own calls.
    func contentImage(_ poiId: String, of content: PlaceContent) -> Data? {
        guard content[poiId]?.heroImage != nil,
              let result = try? KnzJSON.decode(ContentImageResult.self, session.call("content.image", KnzJSON.encode(["poi_id": poiId]))),
              let image = result.image else { return nil }
        return Data(base64Encoded: image.base64)
    }

    private func contentSummary(_ lang: Lang) -> ContentSummary? {
        try? KnzJSON.decode(ContentSummary.self, session.call("content.summary", KnzJSON.encode(["lang": lang.code])))
    }

    /// A badge filter on a result set means nothing once its sidecar is gone or swapped: queried again.
    private func refreshResults() {
        guard let results = state.phase.results else { return }
        var filter = results.filter
        if let badge = filter.badge, !state.placeContent.badges.contains(badge) { filter.badge = nil }
        setResultFilter(filter)
    }

    private struct ContentImage: Decodable {
        var base64: String
    }

    private struct ContentImageResult: Decodable {
        var image: ContentImage?
    }

    // MARK: Loading

    func load(info: PackageInfo, pois: [Poi], lang: Lang) {
        stopFieldTrace(triggerShare: false)
        stopLiveSensorsAndRecording()
        resetGuidance()
        let visible = pois.filter { !$0.hidden }
        let home = visible.first { $0.category == "exit" } ?? visible.first
        let summary = try? KnzJSON.decode(CategoriesResult.self, session.call("search.categories", ""))
        var next = UiState()
        next.lang = lang
        next.station = info
        next.pois = visible
        next.categories = summary?.chips.filter { $0.count > 0 } ?? []
        next.allCategories = summary?.categories.filter { $0.count > 0 } ?? []
        next.hasZones = summary?.hasZones ?? false
        next.homePoiId = home?.poiId
        next.preferIndoor = state.preferIndoor
        next.autoWalk = state.autoWalk
        next.showDemoControls = state.showDemoControls
        next.walkSpeed = state.walkSpeed
        next.cutawayMode = state.cutawayMode
        next.explode = state.explode
        next.voicePref = state.voicePref
        next.hapticsEnabled = state.hapticsEnabled
        next.prepareHaptics = state.prepareHaptics
        next.liveSensorsEnabled = state.liveSensorsEnabled
        next.tripRecordingEnabled = state.tripRecordingEnabled
        next.fieldToolsUnlocked = state.fieldToolsUnlocked
        next.lastFieldTracePath = state.lastFieldTracePath ?? fieldTraceRecorder?.lastFinishedPath
        next.mySpots = mySpotsStore.resolveAll(station: info, pois: visible)
        state = next
        // A new map opens on a single floor at the default spread: carry the user's choice over.
        if next.cutawayMode != .singleFloor { mapCall("map.set_cutaway_mode", ["mode": next.cutawayMode.rawValue]) }
        if next.explode != FloorRailModel.defaultExplode { mapCall("map.set_explode", ["factor": next.explode]) }
        threeD = false
        sentMarkers = []
        sentResultSet = []
        returnToResults = nil
        returnToMySpots = false
        endedNavSnapshot = nil
        hereIsSynthetic = false
        if let home {
            if next.isDemo {
                seedDemoPosition(at: home.poiId)
            } else {
                frameCamera(on: home)
            }
        }
        syncMarkers()
        if let pending = pendingAnchorUrl {
            pendingAnchorUrl = nil
            _ = scanAnchor(pending)
        }
    }

    private var pendingAnchorUrl: String?

    func setLang(_ lang: Lang) {
        state.lang = lang
        // Sidecar text is resolved per language by the core: the same records, read again.
        if state.placeContent.loaded, let summary = contentSummary(lang) {
            state.placeContent.records = PlaceContent.of(summary).records
        }
        guard state.phase.navigation != nil else { return }
        if let res = navCall("nav.set_options", ["locale": lang.code, "now_ms": timestamp()]),
           let nextNav = res.nav {
            liveNav = nextNav
            if var nav = state.phase.navigation {
                nav.nav = nextNav
                state.phase = .navigating(nav)
            }
            dispatchCues(from: nextNav)
        }
    }

    func setVoicePref(_ pref: VoicePreference) {
        state.voicePref = pref
        defaults.set(pref.rawValue, forKey: Self.keyVoicePref)
        if pref == .off {
            onCancelSpeech()
        }
        guard state.phase.navigation != nil else { return }
        if let res = navCall("nav.set_options", ["voice": effectiveVoiceMode(), "now_ms": timestamp()]),
           let nextNav = res.nav {
            liveNav = nextNav
            if var nav = state.phase.navigation {
                nav.nav = nextNav
                state.phase = .navigating(nav)
            }
            dispatchCues(from: nextNav)
        }
    }

    func setHapticsEnabled(_ enabled: Bool) {
        state.hapticsEnabled = enabled
        defaults.set(enabled, forKey: Self.keyHapticsEnabled)
    }

    func setPrepareHaptics(_ enabled: Bool) {
        state.prepareHaptics = enabled
        defaults.set(enabled, forKey: Self.keyPrepareHaptics)
    }

    /// Plays a sample directional haptic pattern from Settings so riders can learn left vs right.
    func previewHaptic(_ kind: String) {
        guard state.hapticsEnabled else { return }
        onHaptic(kind)
    }

    func setLiveSensorsEnabled(_ enabled: Bool) {
        if !enabled {
            reducedAccuracyHintShown = false
            state.liveSensorsEnabled = false
            defaults.set(false, forKey: Self.keyLiveSensorsEnabled)
            syncSensorsForNavigation()
            return
        }

        let locStatus = sensorCollector?.locationStatus ?? .authorizedFull
        if locStatus == .denied {
            reducedAccuracyHintShown = false
            state.liveSensorsEnabled = false
            defaults.set(false, forKey: Self.keyLiveSensorsEnabled)
            syncSensorsForNavigation()
            toast(
                Str.sensorPermissionDenied,
                actionLabel: Str.openSettings,
                action: .openSettings,
                durationMs: Self.undoToastDurationMs
            )
            return
        }

        state.liveSensorsEnabled = true
        defaults.set(true, forKey: Self.keyLiveSensorsEnabled)
        if hereIsSynthetic {
            forgetPosition()
            if let nav = state.phase.navigation { restartTripWithoutDemoPosition(nav) }
        } else if var nav = state.phase.navigation, (liveWalk ?? nav.walk).playing {
            var pausedWalk = liveWalk ?? nav.walk
            pausedWalk.playing = false
            liveWalk = pausedWalk
            nav.walk = pausedWalk
            state.phase = .navigating(nav)
        }
        syncSensorsForNavigation()
        sensorCollector?.requestPermissionsIfNeeded()
        if locStatus == .authorizedReducedAccuracy && !reducedAccuracyHintShown {
            reducedAccuracyHintShown = true
            toast(
                Str.reducedAccuracyHint,
                actionLabel: Str.openSettings,
                action: .openSettings,
                durationMs: Self.undoToastDurationMs
            )
        }
    }

    func setShowDemoControls(_ enabled: Bool) {
        state.showDemoControls = enabled
        defaults.set(enabled, forKey: Self.keyShowDemoControls)
    }

    func sensorCollector(_ collector: any SensorCollecting, didUpdateLocationStatus status: SensorLocationStatus) {
        onLocationStatusChanged(status)
    }

    func onLocationStatusChanged(_ status: SensorLocationStatus) {
        guard state.liveSensorsEnabled else { return }
        switch status {
        case .denied:
            reducedAccuracyHintShown = false
            state.liveSensorsEnabled = false
            defaults.set(false, forKey: Self.keyLiveSensorsEnabled)
            syncSensorsForNavigation()
            toast(
                Str.sensorPermissionDenied,
                actionLabel: Str.openSettings,
                action: .openSettings,
                durationMs: Self.undoToastDurationMs
            )
        case .authorizedReducedAccuracy:
            if !reducedAccuracyHintShown {
                reducedAccuracyHintShown = true
                toast(
                    Str.reducedAccuracyHint,
                    actionLabel: Str.openSettings,
                    action: .openSettings,
                    durationMs: Self.undoToastDurationMs
                )
            }
        case .authorizedFull:
            reducedAccuracyHintShown = false
        case .notDetermined:
            break
        }
    }

    func setTripRecordingEnabled(_ enabled: Bool) {
        state.tripRecordingEnabled = enabled
        defaults.set(enabled, forKey: Self.keyTripRecordingEnabled)
        syncSensorsForNavigation()
    }

    /// Registers a tap on the App Version row; 5 taps within 3 seconds unlocks Field Diagnostics.
    @discardableResult
    func onAppVersionTap(nowMs: Int64? = nil) -> Bool {
        guard !state.fieldToolsUnlocked else { return false }
        let ts = nowMs ?? now()
        guard versionTapUnlocker.registerTap(nowMs: ts) else { return false }
        unlockFieldTools()
        return true
    }

    func unlockFieldTools() {
        state.fieldToolsUnlocked = true
        defaults.set(true, forKey: Self.keyFieldToolsUnlocked)
        if state.hapticsEnabled {
            onHaptic("tick")
        }
        toast(Str.fieldToolsUnlockedToast)
    }

    /// Starts or stops opt-in Field Trace JSONL recording; stopping triggers share when `triggerShareOnStop` is true.
    @discardableResult
    func setFieldTraceRecording(_ enabled: Bool, triggerShareOnStop: Bool = true) -> URL? {
        if !enabled {
            return stopFieldTrace(triggerShare: triggerShareOnStop)
        }
        guard !state.fieldTraceRecording, let recorder = fieldTraceRecorder else { return nil }
        let s = state
        let demoWalkPlaying = (liveWalk ?? s.phase.navigation?.walk)?.playing == true
        if s.liveSensorsEnabled && !demoWalkPlaying && sensorCollector?.isActive != true {
            sensorCollector?.start()
        }
        let liveActive = sensorCollector?.isActive == true
        let rawStationId = s.station?.stationId ?? ""
        let stationId = rawStationId.isBlank ? "station" : rawStationId
        let gen = Int(s.station?.generation ?? 0)
        guard let startedMono = recorder.start(
            stationId: stationId,
            packageGeneration: gen,
            liveSensorsActive: liveActive
        ) else {
            return nil
        }
        sensorCollector?.setTraceSink(recorder)
        state.fieldTraceRecording = true
        state.fieldTraceStartedMonotonicMs = startedMono
        state.fieldTraceMarkCount = 0
        state.pendingFieldTraceSharePath = nil
        maybeRecordEngineSnapshot(force: true)
        return nil
    }

    @discardableResult
    func stopFieldTrace(triggerShare: Bool = false) -> URL? {
        guard state.fieldTraceRecording || fieldTraceRecorder?.isRecording == true else { return nil }
        sensorCollector?.setTraceSink(nil)
        let url = fieldTraceRecorder?.stop()
        state.fieldTraceRecording = false
        state.fieldTraceStartedMonotonicMs = nil
        state.fieldTraceMarkCount = 0
        if let path = url?.path {
            state.lastFieldTracePath = path
            if triggerShare {
                state.pendingFieldTraceSharePath = path
            }
        }
        syncSensorsForNavigation()
        return url
    }

    /// Records a numbered manual checkpoint (`mark`) at the current estimated position, with optional ground truth.
    @discardableResult
    func recordFieldTraceMark(
        label: String? = nil,
        gtLabel: String? = nil,
        gtNodeId: Int? = nil,
        gtFloorId: String? = nil,
        gtXM: Double? = nil,
        gtYM: Double? = nil
    ) -> Int? {
        guard state.fieldTraceRecording, let recorder = fieldTraceRecorder else { return nil }
        let here = liveHere ?? state.here
        let xM = (here?.xyz.count ?? 0) >= 1 ? here?.xyz[0] : nil
        let yM = (here?.xyz.count ?? 0) >= 2 ? here?.xyz[1] : nil
        guard let seq = recorder.recordMark(
            label: label,
            floorId: here?.levelId,
            xM: xM,
            yM: yM,
            gtLabel: gtLabel,
            gtNodeId: gtNodeId,
            gtFloorId: gtFloorId,
            gtXM: gtXM,
            gtYM: gtYM
        ) else {
            return nil
        }
        state.fieldTraceMarkCount = seq
        if state.hapticsEnabled {
            onHaptic("tick")
        }
        maybeRecordEngineSnapshot(force: true)
        return seq
    }

    /// Periodic (~2 Hz) engine snapshot heartbeat called while the HUD recording pill is visible.
    func pollFieldTraceSnapshot() {
        maybeRecordEngineSnapshot(force: false)
    }

    func consumeFieldTraceShare() {
        if state.pendingFieldTraceSharePath != nil {
            state.pendingFieldTraceSharePath = nil
        }
    }

    private func maybeRecordEngineSnapshot(force: Bool) {
        guard state.fieldTraceRecording, let recorder = fieldTraceRecorder else { return }
        let s = state
        let here = liveHere ?? s.here
        let phaseWire: String
        switch s.phase {
        case .browse: phaseWire = "explore"
        case .search: phaseWire = "search"
        case .results: phaseWire = "results"
        case .mySpots: phaseWire = "my_spots"
        case .detail: phaseWire = "detail"
        case .designated: phaseWire = "designated"
        case .preview: phaseWire = "preview"
        case .pickOnMap: phaseWire = "pick_on_map"
        case .navigating: phaseWire = "navigating"
        }
        let navPhase = s.phase.navigation
        let activeStepIdx = liveNav?.stepIndex
            ?? navPhase?.nav?.stepIndex
            ?? liveProgress?.stepIndex
            ?? navPhase?.progress?.stepIndex
        let remainingM = liveNav?.hud.remainingM
            ?? navPhase?.nav?.hud.remainingM
            ?? liveProgress?.remainingM
            ?? navPhase?.progress?.remainingM
        let routeProfile = navPhase?.profile.rawValue ?? s.phase.preview?.profile.rawValue
        let xM = (here?.xyz.count ?? 0) >= 1 ? here?.xyz[0] : nil
        let yM = (here?.xyz.count ?? 0) >= 2 ? here?.xyz[1] : nil
        let tierStr: String? = here.flatMap { $0.tier.isBlank ? nil : $0.tier }
        let verticalModeStr: String? = here?.vertical?.mode.flatMap { $0.isBlank ? nil : $0 }
        let radioVerdictStr: String? = here?.radio?.verdict.flatMap { $0.isBlank ? nil : $0 }
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase: phaseWire,
                floorId: here?.levelId,
                xM: xM,
                yM: yM,
                headingDeg: here?.headingDeg,
                confidence: here?.floorConfidence,
                uncertaintyM: here?.accuracyM,
                stale: here == nil || PositionStatus.of(here) != .locked,
                activeStepIdx: activeStepIdx,
                remainingM: remainingM,
                routeProfile: routeProfile,
                tier: tierStr,
                nodeId: here?.nodeId,
                edgeId: here?.edgeId,
                floorLocked: here?.floorLocked,
                zoneAmbiguous: here?.zoneAmbiguous,
                hypotheses: here?.hypotheses,
                verticalMode: verticalModeStr,
                baroQuarantined: here?.baro?.quarantined,
                pistonSpikeRejected: here?.baro?.pistonSpikeRejected,
                spikesRejectedTotal: here?.baro?.spikesRejectedTotal,
                baroAltitudeM: here?.baro?.altitudeM,
                baroFilteredHpa: here?.baro?.filteredHpa,
                radioVerdict: radioVerdictStr
            ),
            force: force
        )
    }

    private func recordFieldTraceUserFix(kind: String, payload: [String: Any]) {
        guard state.fieldTraceRecording else { return }
        fieldTraceRecorder?.recordUserFix(kind: kind, payload: payload)
    }

    private func shouldAcceptLiveSensors() -> Bool {
        let s = state
        let demoWalkPlaying = (liveWalk ?? s.phase.navigation?.walk)?.playing == true
        return s.liveSensorsEnabled && !demoWalkPlaying && (s.phase.navigation != nil || s.fieldTraceRecording)
    }

    func shutdownSensors() {
        stopFieldTrace(triggerShare: false)
        stopLiveSensorsAndRecording()
        if sensorCollector?.delegate === self {
            sensorCollector?.delegate = nil
        }
    }

    private func syncSensorsForNavigation() {
        let s = state
        let demoWalkPlaying = (liveWalk ?? s.phase.navigation?.walk)?.playing == true
        let shouldRunSensors = s.liveSensorsEnabled && !demoWalkPlaying && (s.phase.navigation != nil || s.fieldTraceRecording)
        let shouldRunTrip = s.phase.navigation != nil && s.liveSensorsEnabled && !demoWalkPlaying && s.tripRecordingEnabled
        if shouldRunSensors {
            if sensorCollector?.isActive != true {
                sensorCollector?.start()
            }
            if s.fieldTraceRecording, let recorder = fieldTraceRecorder {
                sensorCollector?.setTraceSink(recorder)
            }
            if shouldRunTrip && tripRecorder?.isRecording != true {
                let stationId = s.station?.stationId ?? "unknown"
                let gen = Int(s.station?.generation ?? 0)
                tripRecorder?.start(stationId: stationId, packageGeneration: gen)
            } else if !shouldRunTrip && tripRecorder?.isRecording == true {
                _ = tripRecorder?.stop()
            }
        } else {
            stopLiveSensorsAndRecording()
        }
    }

    private func stopLiveSensorsAndRecording() {
        if sensorCollector?.isActive == true {
            sensorCollector?.stop()
        }
        if tripRecorder?.isRecording == true {
            _ = tripRecorder?.stop()
        }
    }

    func sensorCollector(_ collector: any SensorCollecting, didFlush payload: [String: Any]) {
        guard shouldAcceptLiveSensors() else { return }
        if state.phase.navigation != nil && state.tripRecordingEnabled {
            tripRecorder?.recordSensors(payload)
        }
        let encoded = KnzJSON.encode(payload)
        if let sessionQueue {
            sessionQueue.callAsync("position.sensors", encoded) { [weak self] outcome in
                guard let self, self.shouldAcceptLiveSensors() else { return }
                if case .success(let raw) = outcome,
                   let result = try? KnzJSON.decode(PositionResult.self, raw) {
                    self.requestRender()
                    self.applyPositionResult(result, forcePublish: true)
                }
            }
        } else if let raw = try? mirrored("position.sensors", payload),
                  let result = try? KnzJSON.decode(PositionResult.self, raw) {
            applyPositionResult(result, forcePublish: true)
        }
    }

    func onLiveSensorBatch(_ payload: [String: Any]) {
        guard shouldAcceptLiveSensors() else { return }
        if state.phase.navigation != nil && state.tripRecordingEnabled {
            tripRecorder?.recordSensors(payload)
        }
        guard let raw = try? mirrored("position.sensors", payload),
              let result = try? KnzJSON.decode(PositionResult.self, raw) else { return }
        requestRender()
        applyPositionResult(result, forcePublish: true)
    }

    // MARK: Browse, search, detail

    /// Leaving a route preview for search drops the previewed route, as the web app does, and the preview's 3D overview with it.
    func openSearch() {
        if state.phase.preview != nil {
            clearRoute()
            showStationPlan()
        }
        if case .detail = state.phase { clearSelection() }
        returnToResults = nil
        returnToMySpots = false
        let s = state
        let sorted = s.pois.sorted { $0.name.get(s.lang) < $1.name.get(s.lang) }
        state.phase = .search(query: "", results: sorted, purpose: .browse)
        syncMarkers()
        syncResultSet()
    }

    /// Opens a station category / quick-chip in result-set mode, pinning matching places on the map.
    func openCategory(_ chip: CategoryChip) {
        if state.phase.preview != nil {
            clearRoute()
            showStationPlan()
        }
        if case .detail = state.phase { clearSelection() }
        returnToResults = nil
        returnToMySpots = false
        let filter = ResultFilter()
        let found = queryResults(categoryId: chip.id, query: nil, filter: filter, activeLevelId: nil)
        state.phase = .results(
            ResultSetState(
                title: chip.label,
                categoryId: chip.id,
                iconId: chip.iconId,
                query: nil,
                results: found.hits,
                filter: filter,
                recovery: found.recovery
            )
        )
        syncMarkers()
        syncResultSet()
    }

    /// Submits the current browse search text into result-set mode so matching places appear as pins on the map.
    func submitSearch() {
        guard case .search(let query, _, .browse) = state.phase, !query.isBlank else { return }
        returnToResults = nil
        returnToMySpots = false
        let filter = ResultFilter()
        let found = queryResults(categoryId: nil, query: query, filter: filter, activeLevelId: nil)
        state.phase = .results(
            ResultSetState(
                title: L10n(query, query),
                categoryId: nil,
                iconId: nil,
                query: query,
                results: found.hits,
                filter: filter,
                recovery: found.recovery
            )
        )
        syncMarkers()
        syncResultSet()
    }

    /// Updates filters on the active result set, re-querying the core and refreshing map result pins.
    func setResultFilter(_ filter: ResultFilter, activeLevelId: String? = nil) {
        guard case .results(var current) = state.phase else { return }
        var effective = filter
        if !state.hasZones {
            effective.paid = .all
        }
        let levelId = effective.thisFloor ? (activeLevelId ?? state.here?.levelId) : nil
        let found = queryResults(
            categoryId: current.categoryId,
            query: current.query,
            filter: effective,
            activeLevelId: levelId
        )
        current.filter = effective
        current.results = found.hits
        current.recovery = found.recovery
        state.phase = .results(current)
        syncResultSet()
    }

    /// Ranks by walking time from where the traveller is (the route preview's profile and indoor
    /// preference, so a row's minutes match the preview); nil when the app does not know where that is.
    private func walkingRank(_ s: UiState) -> [String: Any]? {
        guard let from = endpointPayload(.currentLocation, s) else { return nil }
        return [
            "from": from,
            "profile": RouteProfile.fastest.rawValue,
            "prefer_indoor": s.preferIndoor,
        ]
    }

    private func queryResults(categoryId: String?, query: String?, filter: ResultFilter, activeLevelId: String?) -> (hits: [Poi], recovery: SearchRecovery?) {
        // The badge filter runs on the hits, so it must see every match, not the first 200.
        var payload: [String: Any] = ["lang": state.lang.bcp47, "limit": filter.badge == nil ? 200 : PlaceContent.badgeSearchLimit]
        if let rank = walkingRank(state) { payload["rank_by_walking"] = rank }
        if let categoryId { payload["category"] = categoryId }
        if let query, !query.isBlank { payload["text"] = query }
        if let activeLevelId, !activeLevelId.isBlank { payload["level_id"] = activeLevelId }
        if state.hasZones && filter.paid != .all { payload["paid"] = filter.paid.rawValue }
        if filter.accessibleOnly { payload["accessible_only"] = true }
        let found = try? KnzJSON.decode(SearchResult.self, session.call("search.query", KnzJSON.encode(payload)))
        let content = state.placeContent
        let rawHits = found?.hits.filter { poi in
            guard !poi.hidden else { return false }
            guard let badge = filter.badge else { return true }
            return content.has(poi.poiId, badge)
        } ?? []
        let hits: [Poi]
        if state.canUseCurrentLocation {
            hits = rawHits
        } else {
            let lang = state.lang
            hits = rawHits.map { poi -> Poi in
                var stripped = poi
                stripped.walkS = nil
                stripped.walkM = nil
                return stripped
            }.sorted { $0.name.get(lang) < $1.name.get(lang) }
        }
        return (hits, found?.recovery)
    }

    /// Opens search to replace the origin or destination of the active route preview without dropping it.
    func editEndpoint(_ slot: RouteEndpointSlot) {
        guard let preview = state.phase.preview else { return }
        let s = state
        let sorted = s.pois.sorted { $0.name.get(s.lang) < $1.name.get(s.lang) }
        state.phase = .search(query: "", results: sorted, purpose: .pickEndpoint(slot: slot, returnTo: preview))
        syncMarkers()
    }

    func setQuery(_ query: String) {
        let s = state
        guard case .search(_, _, let purpose) = s.phase else { return }
        let results: [Poi]
        if query.isBlank {
            results = s.pois.sorted { $0.name.get(s.lang) < $1.name.get(s.lang) }
        } else {
            var payload: [String: Any] = ["text": query, "lang": s.lang.bcp47, "limit": 40]
            if let rank = walkingRank(s) { payload["rank_by_walking"] = rank }
            let found = try? KnzJSON.decode(SearchResult.self, session.call("search.query", KnzJSON.encode(payload)))
            let rawHits = found?.hits.filter { !$0.hidden } ?? []
            if s.canUseCurrentLocation {
                results = rawHits
            } else {
                let lang = s.lang
                results = rawHits.map { poi -> Poi in
                    var stripped = poi
                    stripped.walkS = nil
                    stripped.walkM = nil
                    return stripped
                }.sorted { $0.name.get(lang) < $1.name.get(lang) }
            }
        }
        state.phase = .search(query: query, results: results, purpose: purpose)
    }

    func selectPoi(_ poiId: String) {
        guard let poi = state.pois.first(where: { $0.poiId == poiId }) else { return }
        if case .search(_, _, .pickEndpoint(let slot, let returnTo)) = state.phase {
            applyEndpoint(returnTo, slot: slot, endpoint: .place(poi))
            return
        }
        switch state.phase {
        case .results(let current):
            returnToResults = current
            returnToMySpots = false
        case .mySpots:
            returnToResults = nil
            returnToMySpots = true
        case .detail, .designated:
            break
        default:
            returnToResults = nil
            returnToMySpots = false
        }
        mapCall("map.focus_poi", ["poi_id": poiId, "select": true])
        state.phase = .detail(poi)
        syncMarkers()
        syncResultSet()
    }

    /// Tapping a result pin on the map opens that POI's detail sheet while keeping the result set active.
    func onResultPinTap(_ labelId: Int, catalog: [LabelInfo]) {
        guard labelId >= 0, labelId < catalog.count, let poiId = catalog[labelId].poiId else { return }
        selectPoi(poiId)
    }

    /// Fills the endpoint being edited with the traveller's current location (swapping cleanly if already on the other end).
    func selectCurrentLocationForEndpoint() {
        let s = state
        guard case .search(_, _, .pickEndpoint(let slot, let preview)) = s.phase,
              s.canUseCurrentLocation else { return }
        var next = preview
        switch slot {
        case .origin:
            if preview.destination == .currentLocation && preview.origin != .currentLocation {
                next.origin = .currentLocation
                next.destination = preview.origin
            } else {
                next.origin = .currentLocation
            }
        case .destination:
            if preview.origin == .currentLocation && preview.destination != .currentLocation {
                next.origin = preview.destination
                next.destination = .currentLocation
            } else {
                next.destination = .currentLocation
            }
        }
        replanPreview(next)
    }

    /// Enters map-pick mode for the endpoint currently being chosen.
    func beginMapPick() {
        guard case .search(_, _, .pickEndpoint(let slot, let returnTo)) = state.phase else { return }
        state.phase = .pickOnMap(slot: slot, returnTo: returnTo)
    }

    /// Resolves the fixed centre-pin coordinate in points via `map.pick` and applies it to the edited endpoint.
    func confirmMapPick(x: Double, y: Double) {
        let s = state
        guard case .pickOnMap(let slot, let returnTo) = s.phase else { return }
        let raw = mapCall("map.pick", ["x_pt": x, "y_pt": y, "select": false])
        let pick = raw.flatMap { try? KnzJSON.decode(PickResult.self, $0) }
        guard let hit = pick?.hit else {
            toast(Str.pickOffMapToast)
            return
        }
        let endpoint: RouteEndpoint?
        if let poiId = hit.poiId, let poi = s.pois.first(where: { $0.poiId == poiId }) {
            endpoint = .place(poi)
        } else {
            endpoint = pickedPoint(hit, s).map { .picked($0) }
        }
        guard let endpoint else {
            toast(Str.pickOffMapToast)
            return
        }
        applyEndpoint(returnTo, slot: slot, endpoint: endpoint)
    }

    /// The floor spot a pick hit, with its level and storey name; nil without a position or a level.
    private func pickedPoint(_ hit: PickHit, _ s: UiState) -> PickedPoint? {
        guard hit.enu.count >= 2 else { return nil }
        let floors = s.station?.floors ?? []
        let floorGroup = floors.indices.contains(hit.floor) ? floors[hit.floor] : nil
        guard let levelId = hit.levelId ?? floorGroup?.canonicalLevelId else { return nil }
        let levelShort = s.station?.levels.first { $0.levelId == levelId }?.shortName
        let resolvedFloor: String?
        if let short = levelShort, !short.isBlank {
            resolvedFloor = short
        } else if let groupShort = floorGroup?.shortName, !groupShort.isBlank {
            resolvedFloor = groupShort
        } else {
            resolvedFloor = nil
        }
        let existing = s.station.flatMap { station in
            mySpotsStore.findByPoint(stationId: station.stationId, levelId: levelId, eastM: hit.enu[0], northM: hit.enu[1])
        }
        return PickedPoint(
            x: hit.enu[0],
            y: hit.enu[1],
            levelId: levelId,
            floorShortName: resolvedFloor,
            label: existing?.name,
            savedSpotId: existing?.id
        )
    }

    /// A tap on the map, in points. A place's label or room opens the place; an empty stretch of
    /// floor drops a pin there and opens the selected point (指定した場所); off the station, nothing.
    func onMapTap(x: Double, y: Double) {
        let s = state
        switch s.phase {
        case .preview, .pickOnMap, .search(_, _, .pickEndpoint): return
        case .navigating where !s.teleportArmed: return
        default: break
        }
        guard let raw = mapCall("map.pick", ["x_pt": x, "y_pt": y, "select": !s.teleportArmed]),
              let pick = try? KnzJSON.decode(PickResult.self, raw) else { return }
        let hit = pick.hit
        if s.teleportArmed {
            guard let hit else { return }
            var at: [String: Any]
            if let poiId = hit.poiId {
                at = ["poi_id": poiId]
            } else {
                at = ["x": hit.enu.count > 0 ? hit.enu[0] : 0.0, "y": hit.enu.count > 1 ? hit.enu[1] : 0.0]
                if let level = hit.levelId { at["level_id"] = level }
            }
            if pin(at: at) {
                state.teleportArmed = false
                toast(Str.teleportedToast)
            }
            return
        }
        let poi = hit?.poiId.flatMap { id in s.pois.first { $0.poiId == id } }
        let spot = poi == nil ? hit.flatMap { pickedPoint($0, s) } : nil
        if let poi {
            switch s.phase {
            case .results(let current):
                returnToResults = current
                returnToMySpots = false
            case .mySpots:
                returnToResults = nil
                returnToMySpots = true
            case .detail, .designated:
                break
            default:
                returnToResults = nil
                returnToMySpots = false
            }
            state.phase = .detail(poi)
        } else if let spot {
            // A bare spot is no room: the unit the pick highlighted under it is not what was chosen.
            returnToResults = nil
            switch s.phase {
            case .mySpots:
                returnToMySpots = true
            case .detail, .designated:
                break
            default:
                returnToMySpots = false
            }
            clearSelection()
            state.phase = .designated(spot)
        } else {
            switch s.phase {
            case .results, .mySpots:
                break
            case .detail:
                if let saved = returnToResults {
                    clearSelection()
                    returnToResults = nil
                    returnToMySpots = false
                    state.phase = .results(saved)
                } else if returnToMySpots {
                    clearSelection()
                    returnToMySpots = false
                    state.phase = .mySpots
                } else {
                    state.phase = .browse
                }
            case .designated:
                if returnToMySpots {
                    returnToMySpots = false
                    state.phase = .mySpots
                } else {
                    returnToResults = nil
                    state.phase = .browse
                }
            default:
                returnToResults = nil
                returnToMySpots = false
                state.phase = .browse
            }
        }
        syncMarkers()
        syncResultSet()
        // The selected point's sheet stands taller than the browse sheet: glide the pin clear of it,
        // or a spot tapped low on the map ends up under its own sheet.
        if let spot { mapCall("map.fly_to", ["east": spot.x, "north": spot.y]) }
    }

    /// 指定した場所 → ここへ案内: a route from where the traveller is to the pinned spot.
    func directionsToPoint() {
        guard case .designated(let point) = state.phase else { return }
        replanPreview(RoutePreview(origin: .currentLocation, destination: .picked(point), profile: .fastest, preferIndoor: state.preferIndoor))
    }

    /// 指定した場所 → ここから出発: the pinned spot becomes the start, and search opens for where to go.
    func startFromPoint() {
        guard case .designated(let point) = state.phase else { return }
        replanPreview(RoutePreview(origin: .picked(point), destination: .currentLocation, profile: .fastest, preferIndoor: state.preferIndoor))
        editEndpoint(.destination)
    }

    /// The close button of a sheet, or Cancel: one step up the flow. Returns false at the top.
    @discardableResult
    func back() -> Bool {
        switch state.phase {
        case .browse:
            guard state.teleportArmed else { return false }
            state.teleportArmed = false
        case .search(_, _, let purpose):
            switch purpose {
            case .browse:
                state.phase = .browse
            case .pickEndpoint(_, let returnTo):
                state.phase = .preview(returnTo)
            }
        case .pickOnMap(_, let returnTo):
            state.phase = .preview(returnTo)
        case .results:
            returnToResults = nil
            returnToMySpots = false
            state.phase = .browse
        case .mySpots:
            returnToResults = nil
            returnToMySpots = false
            state.phase = .browse
        case .detail:
            // The place is closed: its label and its room are no longer picked out.
            clearSelection()
            if let saved = returnToResults {
                returnToResults = nil
                returnToMySpots = false
                state.phase = .results(saved)
            } else if returnToMySpots {
                returnToMySpots = false
                state.phase = .mySpots
            } else {
                state.phase = .browse
            }
        case .designated:
            // The pin goes with its sheet (syncMarkers below).
            returnToResults = nil
            if returnToMySpots {
                returnToMySpots = false
                state.phase = .mySpots
            } else {
                state.phase = .browse
            }
        case .preview(let preview):
            clearRoute()
            showStationPlan()
            if case .place(let poi) = preview.destination {
                mapCall("map.focus_poi", ["poi_id": poi.poiId, "select": true])
                state.phase = .detail(poi)
            } else {
                state.phase = .browse
            }
        case .navigating(let nav):
            if nav.optionsOpen {
                setNavOptionsOpen(false)
            } else if !nav.following {
                setFollowing(true)
            } else {
                return false
            }
        }
        syncMarkers()
        syncResultSet()
        return true
    }

    // MARK: Route preview

    func directions(to destination: Poi, profile: RouteProfile = .fastest) {
        replanPreview(
            RoutePreview(
                origin: .currentLocation,
                destination: .place(destination),
                profile: profile,
                preferIndoor: state.preferIndoor
            )
        )
    }

    /// Place detail → ここから出発: the place becomes the route's start, and search opens for where to go,
    /// as on a dropped pin or a saved spot. It never moves the traveller; the demo teleport is the
    /// Menu's "move start point" instead.
    func startFromHere(_ poi: Poi) {
        replanPreview(RoutePreview(origin: .place(poi), destination: .currentLocation, profile: .fastest, preferIndoor: state.preferIndoor))
        editEndpoint(.destination)
    }

    func setProfile(_ profile: RouteProfile) {
        guard var preview = state.phase.preview else { return }
        preview.profile = profile
        state.phase = .preview(preview)
        if !preview.sameEndpoints { showProfile(profile) }
    }

    func setPreferIndoor(_ preferIndoor: Bool) {
        state.preferIndoor = preferIndoor
        guard var preview = state.phase.preview else { return }
        preview.preferIndoor = preferIndoor
        replanPreview(preview)
    }

    func swapEndpoints() {
        guard var preview = state.phase.preview else { return }
        let previousOrigin = preview.origin
        preview.origin = preview.destination
        preview.destination = previousOrigin
        replanPreview(preview)
    }

    private func applyEndpoint(_ preview: RoutePreview, slot: RouteEndpointSlot, endpoint: RouteEndpoint) {
        var next = preview
        switch slot {
        case .origin: next.origin = endpoint
        case .destination: next.destination = endpoint
        }
        replanPreview(next)
    }

    private func replanPreview(_ preview: RoutePreview) {
        returnToResults = nil
        returnToMySpots = false
        endedNavSnapshot = nil
        let needsOrigin = (preview.origin == .currentLocation || preview.destination == .currentLocation) && !state.canUseCurrentLocation
        if needsOrigin {
            clearRoute()
            var empty = preview
            empty.options = [:]
            empty.floors = []
            empty.leg = nil
            empty.needsOrigin = true
            state.phase = .preview(empty)
            syncMarkers()
            syncResultSet()
            return
        }
        if preview.sameEndpoints {
            clearRoute()
            var empty = preview
            empty.options = [:]
            empty.floors = []
            empty.leg = nil
            empty.needsOrigin = false
            state.phase = .preview(empty)
            syncMarkers()
            syncResultSet()
            return
        }
        // All profiles as previews (no guidance) for the profile switcher, then the chosen one as the active route.
        var options: [RouteProfile: RoutePlan] = [:]
        for option in RouteProfile.allCases {
            if let plan = plan(from: preview.origin, to: preview.destination, profile: option, preferIndoor: preview.preferIndoor, guidance: false) {
                options[option] = plan
            }
        }
        var updated = preview
        updated.options = options
        updated.needsOrigin = false
        state.phase = .preview(updated)
        showProfile(preview.profile)
        syncResultSet()
    }

    private func showProfile(_ profile: RouteProfile) {
        guard var preview = state.phase.preview, !preview.sameEndpoints else { return }
        // A refused step-free request ends the active route: the map shows no ribbon, never a stepped one.
        let active = plan(from: preview.origin, to: preview.destination, profile: profile, preferIndoor: preview.preferIndoor, guidance: true)
        if active?.outcome == "step_free_blocked_by_outage" {
            pulseStepFreeBlocked()
        }
        if let active, !active.isRoute || active.guidance != nil {
            preview.options[profile] = active
            state.phase = .preview(preview)
        } else {
            clearRoute()
            if preview.options.removeValue(forKey: profile) != nil {
                state.phase = .preview(preview)
            }
        }
        previewMoved = false
        let routed = active?.isRoute == true && active?.guidance != nil
        if routed {
            // The whole trip in 3D first; the 2D plan pages through it a storey at a time (setMapMode).
            setMode(threeD: true)
            mapCall("map.frame_route", nil)
        }
        let floors = routed ? routeFloors() : []
        if var current = state.phase.preview {
            current.floors = floors
            current.leg = nil
            state.phase = .preview(current)
        }
        syncMarkers()
    }

    /// The legs of the session's active route, as the map reports them.
    private func routeFloors() -> [RouteFloor] {
        guard let raw = mapCall("map.route_floors", nil), let found = try? KnzJSON.decode(RouteFloors.self, raw) else { return [] }
        return found.floors
    }

    /// Pages the 2D plan of a previewed route to leg `leg`: its storey, framed on that stretch, with the
    /// floor-change bubbles at its landings. Out of range, nothing changes.
    func showRouteLeg(_ leg: Int) {
        guard var preview = state.phase.preview, preview.floors.indices.contains(leg) else { return }
        mapCall("map.show_route_floor", ["leg_index": leg])
        previewMoved = false
        preview.leg = leg
        state.phase = .preview(preview)
        syncMarkers()
    }

    // MARK: My Spots (PR-F11)

    func openMySpots() {
        switch state.phase {
        case .navigating:
            endNav()
        case .preview, .pickOnMap, .search(_, _, .pickEndpoint):
            clearRoute()
            showStationPlan()
        case .detail:
            clearSelection()
        default:
            break
        }
        returnToResults = nil
        returnToMySpots = false
        refreshMySpots()
        state.phase = .mySpots
        syncMarkers()
        syncResultSet()
    }

    @discardableResult
    func toggleSavePoi(_ poi: Poi) -> SaveSpotResult {
        let s = state
        guard let station = s.station, !station.stationId.isBlank else {
            return .limitReached(limit: maxSpotsPerStation)
        }
        let level = station.levels.first { $0.levelId == poi.levelId }
        let east = (poi.xyz.count > 0 && poi.xyz[0].isFinite) ? poi.xyz[0] : 0.0
        let north = (poi.xyz.count > 1 && poi.xyz[1].isFinite) ? poi.xyz[1] : 0.0
        let up = (poi.xyz.count > 2 && poi.xyz[2].isFinite) ? poi.xyz[2] : (level?.zM ?? 0.0)
        let res = mySpotsStore.togglePoi(
            stationId: station.stationId,
            poiId: poi.poiId,
            levelId: poi.levelId,
            eastM: east,
            northM: north,
            upM: up,
            name: poi.name.get(s.lang)
        )
        refreshMySpots()
        switch res {
        case .saved, .updated: toast(MySpotStrings.savedToast)
        case .removed: toast(MySpotStrings.removedToast)
        case .limitReached: toast(MySpotStrings.limitReached)
        }
        return res
    }

    @discardableResult
    func toggleSavePoint(_ point: PickedPoint) -> SaveSpotResult {
        let s = state
        guard let station = s.station, !station.stationId.isBlank else {
            return .limitReached(limit: maxSpotsPerStation)
        }
        let defaultName: String
        if let custom = point.label, !custom.isBlank {
            defaultName = custom
        } else if let short = point.floorShortName, !short.isBlank {
            defaultName = "\(Str.selectedPoint.get(s.lang)) · \(short)"
        } else {
            defaultName = Str.selectedPoint.get(s.lang)
        }
        let upM = station.levels.first(where: { $0.levelId == point.levelId })?.zM
            ?? station.floors.first(where: { $0.canonicalLevelId == point.levelId || $0.levelIds.contains(point.levelId) })?.zM
            ?? 0.0
        let res = mySpotsStore.togglePoint(
            stationId: station.stationId,
            levelId: point.levelId,
            eastM: point.x,
            northM: point.y,
            upM: upM,
            name: defaultName,
            savedSpotId: point.savedSpotId
        )
        if case .designated(var currentPoint) = state.phase {
            switch res {
            case .saved(let spot), .updated(let spot):
                currentPoint.savedSpotId = spot.id
                currentPoint.label = spot.name
                state.phase = .designated(currentPoint)
            case .removed:
                currentPoint.savedSpotId = nil
                currentPoint.label = nil
                state.phase = .designated(currentPoint)
            case .limitReached:
                break
            }
        } else if case .navigating(var nav) = state.phase,
                  case .picked(var picked) = nav.destination,
                  picked.levelId == point.levelId,
                  hypot(picked.x - point.x, picked.y - point.y) < 0.5 {
            switch res {
            case .saved(let spot), .updated(let spot):
                picked.savedSpotId = spot.id
                picked.label = spot.name
                nav.destination = .picked(picked)
                state.phase = .navigating(nav)
            case .removed:
                picked.savedSpotId = nil
                picked.label = nil
                nav.destination = .picked(picked)
                state.phase = .navigating(nav)
            case .limitReached:
                break
            }
        }
        refreshMySpots()
        switch res {
        case .saved, .updated: toast(MySpotStrings.savedToast)
        case .removed: toast(MySpotStrings.removedToast)
        case .limitReached: toast(MySpotStrings.limitReached)
        }
        return res
    }

    @discardableResult
    func renameMySpot(id: String, newName: String) -> MySpot? {
        guard let updated = mySpotsStore.rename(id: id, newName: newName) else { return nil }
        if case .designated(var currentPoint) = state.phase, currentPoint.savedSpotId == id {
            currentPoint.label = updated.name
            state.phase = .designated(currentPoint)
        }
        refreshMySpots()
        toast(MySpotStrings.renamedToast)
        return updated
    }

    @discardableResult
    func removeMySpot(id: String) -> MySpot? {
        guard let removed = mySpotsStore.remove(id: id) else { return nil }
        if case .designated(var currentPoint) = state.phase, currentPoint.savedSpotId == id {
            currentPoint.savedSpotId = nil
            currentPoint.label = nil
            state.phase = .designated(currentPoint)
        }
        refreshMySpots()
        toast(MySpotStrings.removedToast)
        return removed
    }

    func openSavedSpot(id: String) {
        let s = state
        guard let resolved = s.mySpots.first(where: { $0.spot.id == id }) else { return }
        if s.teleportArmed {
            var at: [String: Any]
            if let poi = resolved.poi {
                at = ["poi_id": poi.poiId]
            } else {
                at = ["x": resolved.eastM, "y": resolved.northM]
                if !resolved.resolvedLevelId.isBlank {
                    at["level_id"] = resolved.resolvedLevelId
                }
            }
            if pin(at: at) {
                state.teleportArmed = false
                toast(Str.teleportedToast)
            }
            return
        }
        if case .navigating = s.phase {
            return
        }
        if case .pickOnMap(let slot, let returnTo) = s.phase {
            applyEndpoint(returnTo, slot: slot, endpoint: resolved.toRouteEndpoint())
            return
        }
        if case .search(_, _, .pickEndpoint(let slot, let returnTo)) = s.phase {
            applyEndpoint(returnTo, slot: slot, endpoint: resolved.toRouteEndpoint())
            return
        }
        if case .preview = s.phase {
            clearRoute()
            showStationPlan()
        }
        if let poi = resolved.poi {
            selectPoi(poi.poiId)
            return
        }
        returnToResults = nil
        switch s.phase {
        case .mySpots:
            returnToMySpots = true
        case .detail, .designated:
            break
        default:
            returnToMySpots = false
        }
        clearSelection()
        focusLevel(resolved.resolvedLevelId)
        state.phase = .designated(resolved.toPickedPoint())
        syncMarkers()
        syncResultSet()
        mapCall("map.fly_to", ["east": resolved.eastM, "north": resolved.northM])
    }

    func routeToSavedSpot(id: String, profile: RouteProfile = .fastest) {
        guard let resolved = state.mySpots.first(where: { $0.spot.id == id }) else { return }
        replanPreview(
            RoutePreview(
                origin: .currentLocation,
                destination: resolved.toRouteEndpoint(),
                profile: profile,
                preferIndoor: state.preferIndoor
            )
        )
    }

    func startFromSavedSpot(id: String) {
        guard let resolved = state.mySpots.first(where: { $0.spot.id == id }) else { return }
        replanPreview(
            RoutePreview(
                origin: resolved.toRouteEndpoint(),
                destination: .currentLocation,
                profile: .fastest,
                preferIndoor: state.preferIndoor
            )
        )
        editEndpoint(.destination)
    }

    func selectSavedSpotForEndpoint(id: String) {
        guard case .search(_, _, .pickEndpoint(let slot, let returnTo)) = state.phase,
              let resolved = state.mySpots.first(where: { $0.spot.id == id }) else { return }
        applyEndpoint(returnTo, slot: slot, endpoint: resolved.toRouteEndpoint())
    }

    private func focusLevel(_ levelId: String) {
        if !levelId.isBlank {
            mapCall("map.set_floor", ["level_id": levelId])
        }
    }

    private func refreshMySpots() {
        state.mySpots = mySpotsStore.resolveAll(station: state.station, pois: state.pois)
        syncMarkers()
    }

    /// A tap on a marker the shell drew: a floor-change bubble pages the route, or a saved star opens that spot.
    func onMarkerTap(_ id: Int) {
        if id >= StationController.markerSavedSpotBase {
            if let spotId = state.markers.first(where: { $0.id == id })?.spotId {
                openSavedSpot(id: spotId)
            }
            return
        }
        guard let leg = state.phase.preview?.leg else { return }
        switch id {
        case StationController.markerNext: showRouteLeg(leg + 1)
        case StationController.markerBack: showRouteLeg(leg - 1)
        default: break
        }
    }

    /// The markers the phase calls for, plus star markers for all saved spots on the active station.
    private func wantedMarkers() -> [MapMarker] {
        var phaseMarkers: [MapMarker] = []
        switch state.phase {
        case .designated(let point):
            phaseMarkers = [MapMarker(id: StationController.markerDesignated, kind: .designatedPoint, levelId: point.levelId, eastM: point.x, northM: point.y)]
        case .preview(let preview):
            if let leg = preview.leg, preview.floors.indices.contains(leg) {
                let floor = preview.floors[leg]
                let name = { (i: Int) in preview.floors.indices.contains(i) ? preview.floors[i].shortName : nil }
                if let a = floor.nextAnchor {
                    phaseMarkers.append(MapMarker(id: StationController.markerNext, kind: .transitionNext, levelId: floor.levelId, eastM: a.eastM, northM: a.northM, floorName: name(leg + 1)))
                }
                if let a = floor.prevAnchor {
                    phaseMarkers.append(MapMarker(id: StationController.markerBack, kind: .transitionBack, levelId: floor.levelId, eastM: a.eastM, northM: a.northM, floorName: name(leg - 1)))
                }
            }
        default:
            break
        }
        var savedMarkers: [MapMarker] = []
        for (idx, resolved) in state.mySpots.enumerated() {
            if resolved.resolvedLevelId.isBlank || !resolved.eastM.isFinite || !resolved.northM.isFinite { continue }
            savedMarkers.append(
                MapMarker(
                    id: StationController.markerSavedSpotBase + idx,
                    kind: .savedSpot,
                    levelId: resolved.resolvedLevelId,
                    eastM: resolved.eastM,
                    northM: resolved.northM,
                    floorName: resolved.floorShortName,
                    spotId: resolved.spot.id,
                    label: resolved.spot.name
                )
            )
        }
        return phaseMarkers + savedMarkers
    }

    /// Hands the map the markers the phase calls for, when they changed.
    private func syncMarkers() {
        let wanted = wantedMarkers()
        if state.markers != wanted { state.markers = wanted }
        guard wanted != sentMarkers else { return }
        sentMarkers = wanted
        let records: [[String: Any]] = wanted.map {
            ["id": $0.id, "class": $0.kind.rawValue, "level_id": $0.levelId, "east_m": $0.eastM, "north_m": $0.northM]
        }
        mapCall("map.set_markers", ["markers": records])
    }

    private func wantedResultSet() -> [String] {
        switch state.phase {
        case .results(let current):
            return current.results.map(\.poiId)
        case .detail:
            return returnToResults?.results.map(\.poiId) ?? []
        default:
            return []
        }
    }

    /// Hands the map the active result-set POI IDs whenever they change.
    private func syncResultSet() {
        let wanted = wantedResultSet()
        guard wanted != sentResultSet else { return }
        sentResultSet = wanted
        mapCall("map.set_result_set", ["poi_ids": wanted])
    }

    /// The core does not re-frame a route when the viewport changes: a preview framed while the sheet was
    /// still growing would leave the route's start under it. Frame the previewed route again for the new
    /// room, unless the user has since moved the map: then the view they chose stays until the route changes.
    /// A plan paged to one leg frames that leg again.
    func onViewportChanged() {
        guard !previewMoved, let preview = state.phase.preview, preview.selected?.isRoute == true else { return }
        if let leg = preview.leg, !threeD {
            mapCall("map.show_route_floor", ["leg_index": leg])
        } else {
            mapCall("map.frame_route", nil)
        }
    }

    private func plan(from origin: RouteEndpoint, to destination: RouteEndpoint, profile: RouteProfile, preferIndoor: Bool, guidance: Bool) -> RoutePlan? {
        let s = state
        let floorName = { (levelId: String?) -> String in
            s.station?.levels.first { $0.levelId == levelId }?.shortName ?? "—"
        }
        guard let from = endpointPayload(origin, s), let to = endpointPayload(destination, s) else { return nil }
        var payload: [String: Any] = [
            "from": from,
            "to": to,
            "profile": profile.rawValue,
            "prefer_indoor": preferIndoor,
            "now_unix_ms": now(),
            "guidance": guidance,
        ]
        if guidance {
            let originLabel = origin.l10n(floorName: floorName)
            let destLabel = destination.l10n(floorName: floorName)
            payload["labels"] = [
                "origin": ["ja": originLabel.ja, "en": originLabel.en],
                "destination": ["ja": destLabel.ja, "en": destLabel.en],
            ]
        }
        return try? KnzJSON.decode(RoutePlan.self, mirrored("route.plan", payload))
    }

    /// Nil for the current location without a position fix: no stand-in is routed from or to.
    private func endpointPayload(_ endpoint: RouteEndpoint, _ s: UiState) -> [String: Any]? {
        switch endpoint {
        case .currentLocation:
            return positionPayload(s.here)
        case .place(let poi):
            return ["poi_id": poi.poiId]
        case .picked(let point):
            return ["x": point.x, "y": point.y, "level_id": point.levelId]
        }
    }

    private func positionPayload(_ here: Estimate?) -> [String: Any]? {
        guard let here, here.xyz.count >= 2, let level = here.levelId else { return nil }
        return ["x": here.xyz[0], "y": here.xyz[1], "level_id": level]
    }

    // MARK: Navigation

    /// Live mode took over a trip the demo was walking: the trip's progress and confidence came from
    /// made-up fixes, so it starts again from nothing and waits for the sensors or the traveller's own fix.
    private func restartTripWithoutDemoPosition(_ navigation: Navigation) {
        if navigation.plan.guidance == nil {
            // The core withdrew the route (blocked): there is nothing to start, and the block was
            // measured from the demo's made-up position. The preview plans again from a live fix.
            let stepFree = (liveNav ?? navigation.nav)?.prompt?.kind == "step_free_blocked"
            closeTripToPreview(NavResponse(outcome: stepFree ? "step_free_blocked_by_outage" : "no_route"), trip: navigation)
            if !stepFree { toast(Str.noRouteGeneric) }
            return
        }
        resetGuidance()
        var walk = liveWalk ?? navigation.walk
        walk.progressM = 0
        walk.playing = false
        liveWalk = walk
        liveProgress = nil
        hudPublishAccumS = 0
        navTickAccumS = 0
        let reply = navCall("nav.start", [
            "mode": "live",
            "locale": state.lang.code,
            "voice": effectiveVoiceMode(),
            "profile": navigation.profile.rawValue,
            "prefer_indoor": navigation.preferIndoor,
            "demo_speed": state.walkSpeed,
            "now_ms": timestamp(),
        ])
        guard let started = reply, !started.refused else {
            closeTripToPreview(reply, trip: navigation)
            return
        }
        liveNav = started.nav
        guard var nav = state.phase.navigation else { return }
        nav.walk = walk
        nav.progress = nil
        nav.nav = liveNav
        state.phase = .navigating(nav)
        if let replanned = started.guidance {
            adoptGuidance(replanned, revision: started.routeRevision, progressM: 0)
        } else {
            syncRouteRevision(started.routeRevision, guidance: nil, progressM: 0)
        }
        refreshRouteWarnings(announceAdded: true)
        dispatchCues(from: liveNav)
    }

    /// `nav.start` on a trip already open (live mode took over, or a replay) started nothing: the
    /// core found no route left under the trip's constraints, or could not start one. The trip
    /// closes and its preview shows why, as `startNav` does for a stale preview.
    private func closeTripToPreview(_ started: NavResponse?, trip: Navigation) {
        teardownNavigation(finalHere: liveHere ?? state.here)
        refuseStaleStart(started, preview: RoutePreview(
            origin: trip.origin,
            destination: trip.destination,
            profile: trip.profile,
            preferIndoor: trip.preferIndoor
        ))
    }

    func startNav() {
        let s = state
        guard let preview = s.phase.preview,
              !preview.sameEndpoints,
              let plan = preview.selected, plan.isRoute,
              let guidance = plan.guidance else { return }
        endedNavSnapshot = nil
        resetGuidance()
        let demoPlaying = s.autoWalk && s.isDemo
        let walk = DemoWalk(progressM: 0, totalM: guidance.totalM, playing: demoPlaying, speed: s.walkSpeed)
        followedLevel = nil
        hudPublishAccumS = 0
        navTickAccumS = 0
        liveWalk = walk
        liveHere = s.here
        liveProgress = nil

        let reply = navCall("nav.start", [
            "mode": "live",
            "locale": s.lang.code,
            "voice": effectiveVoiceMode(),
            "profile": preview.profile.rawValue,
            "prefer_indoor": preview.preferIndoor,
            "demo_speed": s.walkSpeed,
            "now_ms": timestamp(),
        ])
        guard let started = reply, !started.refused else {
            refuseStaleStart(reply, preview: preview)
            return
        }
        liveNav = started.nav
        var startedPlan = plan
        if let replanned = started.guidance { startedPlan.guidance = replanned }

        let resolvedOrigin = resolveNavOrigin(preview.origin, here: s.here)
        state.phase = .navigating(
            Navigation(
                destination: preview.destination,
                profile: preview.profile,
                plan: startedPlan,
                walk: walk,
                nav: liveNav,
                preferIndoor: preview.preferIndoor,
                origin: preview.origin,
                resolvedOrigin: resolvedOrigin,
                warnings: plan.warnings,
                routeRevision: started.routeRevision
            )
        )
        if let replanned = started.guidance { adoptGuidance(replanned, revision: started.routeRevision, progressM: 0) }
        refreshRouteWarnings(announceAdded: false)
        dispatchCues(from: liveNav)
        setMode(threeD: true)
        syncMarkers()
        // The demo traveller is put at the start; a live one stays where the sensors or their own fix put them.
        if s.isDemo {
            scrub(to: 0, forcePublish: true)
        } else {
            follow()
        }
        if !walk.playing && s.isDemo && liveNav?.phase.isArrived != true {
            if let paused = navCall("nav.pause", ["now_ms": timestamp()])?.nav {
                liveNav = paused
                if var nav = state.phase.navigation {
                    nav.nav = paused
                    state.phase = .navigating(nav)
                }
                dispatchCues(from: paused)
            }
        }
        syncSensorsForNavigation()
        maybeRecordEngineSnapshot(force: true)
    }

    /// Advances the demo walk by `dt` seconds of wall time.
    /// Drives `position.scrub` + `map.fly_to` smoothly at frame rate, while publishing
    /// `@Observable state` atomically at ~5 Hz (or immediately on step/banner/floor/phase change)
    /// so SwiftUI never invalidates twice per frame.
    func tick(_ dt: Double) {
        guard let navigation = state.phase.navigation else { return }
        let curWalk = liveWalk ?? navigation.walk
        let nextWalk = curWalk.advance(dt)
        if nextWalk == curWalk {
            navTickAccumS += max(0, dt)
            if navTickAccumS >= StationController.navTickIntervalS {
                navTickAccumS = 0
                navHeartbeat()
            }
            return
        }
        liveWalk = nextWalk
        navTickAccumS = 0
        hudPublishAccumS += max(0, dt)
        let forcePublish = nextWalk.arrived
            || nextWalk.playing != curWalk.playing
            || hudPublishAccumS >= StationController.hudPublishIntervalS
        scrub(to: nextWalk.progressM, forcePublish: forcePublish)
    }

    /// `nav.tick`: the trip's time-driven state, and the route revision the core holds now.
    private func navHeartbeat() {
        let ticked = navCall("nav.tick", ["now_ms": timestamp()])
        syncRouteRevision(ticked?.routeRevision, guidance: ticked?.guidance, progressM: ticked?.nav?.progressM)
        if let nextNav = ticked?.nav {
            let significant = navChangedSignificantly(liveNav, nextNav)
            liveNav = nextNav
            if significant, var nav = state.phase.navigation {
                nav.nav = nextNav
                state.phase = .navigating(nav)
            }
            dispatchCues(from: nextNav)
        }
    }

    /// Plays or pauses the walk; playing after arrival walks the route again from the start.
    func setPlaying(_ playing: Bool) {
        guard var navigation = state.phase.navigation else { return }
        // A withdrawn route has nothing to walk until another replaces it.
        if playing && navigation.plan.guidance == nil { return }
        let curWalk = liveWalk ?? navigation.walk
        let replay = playing && (navigation.arrived || curWalk.arrived)
        // The demo walk moves a made-up traveller: live mode never plays it.
        let walkPlays = playing && state.isDemo
        var nextWalk = curWalk
        if replay {
            nextWalk.progressM = 0
        }
        nextWalk.playing = walkPlays
        liveWalk = nextWalk
        hudPublishAccumS = 0
        if replay {
            resetGuidance()
            let reply = navCall("nav.start", [
                "mode": "live",
                "locale": state.lang.code,
                "voice": effectiveVoiceMode(),
                "profile": navigation.profile.rawValue,
                "prefer_indoor": navigation.preferIndoor,
                "demo_speed": state.walkSpeed,
                "now_ms": timestamp(),
            ])
            guard let started = reply, !started.refused else {
                closeTripToPreview(reply, trip: navigation)
                return
            }
            if let nav = started.nav { liveNav = nav }
            navigation.walk = nextWalk
            navigation.nav = liveNav
            navigation.following = navigation.following || replay
            state.phase = .navigating(navigation)
            syncRouteRevision(started.routeRevision, guidance: started.guidance, progressM: 0)
            dispatchCues(from: started.nav)
            // The map may have been left on another storey since arrival: follow from scratch.
            followedLevel = nil
            if state.isDemo {
                scrub(to: 0, forcePublish: true)
            } else {
                follow()
            }
        } else {
            if !playing { onCancelSpeech() }
            var updatedNav: NavState?
            if playing {
                if liveNav?.phase.isPaused == true, let resumed = navCall("nav.resume", ["now_ms": timestamp()])?.nav {
                    liveNav = resumed
                    updatedNav = resumed
                }
            } else if liveNav != nil && liveNav?.phase.isPaused != true && liveNav?.phase.isArrived != true {
                if let paused = navCall("nav.pause", ["now_ms": timestamp()])?.nav {
                    liveNav = paused
                    updatedNav = paused
                }
            }
            var s = state
            if let h = liveHere { s.here = h }
            navigation.walk = nextWalk
            if let p = liveProgress { navigation.progress = p }
            if let n = liveNav { navigation.nav = n }
            s.phase = .navigating(navigation)
            state = s
            dispatchCues(from: updatedNav)
        }
        syncSensorsForNavigation()
    }

    func navPause() { setPlaying(false) }

    func navResume() { setPlaying(true) }

    func setSpeed(_ speed: Double) {
        let clamped = DemoWalk.clampSpeed(speed)
        state.walkSpeed = clamped
        guard var navigation = state.phase.navigation else { return }
        let nextWalk = (liveWalk ?? navigation.walk).withSpeed(clamped)
        liveWalk = nextWalk
        let updated = navCall("nav.set_options", ["demo_speed": clamped, "now_ms": timestamp()])?.nav
        if let updated {
            liveNav = updated
        }
        navigation.walk = nextWalk
        if let n = liveNav { navigation.nav = n }
        state.phase = .navigating(navigation)
        dispatchCues(from: updated)
    }

    func setAutoWalk(_ auto: Bool) {
        state.autoWalk = auto
    }

    /// Scrubs the Demo Walk to `progressM` metres when opt-in developer demo controls are shown.
    func scrubDemoProgress(_ progressM: Double) {
        guard state.isDemo, let navigation = state.phase.navigation else { return }
        let curWalk = liveWalk ?? navigation.walk
        let clamped = min(max(progressM, 0), curWalk.totalM)
        var nextWalk = curWalk
        nextWalk.progressM = clamped
        if clamped >= curWalk.totalM {
            nextWalk.playing = false
        }
        liveWalk = nextWalk
        hudPublishAccumS = 0
        scrub(to: clamped, forcePublish: true)
    }

    func setNavOptionsOpen(_ open: Bool) {
        guard var navigation = state.phase.navigation else { return }
        navigation.optionsOpen = open
        state.phase = .navigating(navigation)
    }

    func toggleNavOptions() {
        guard let navigation = state.phase.navigation else { return }
        setNavOptionsOpen(!navigation.optionsOpen)
    }

    func navStepNext() { navStep("nav.step_through.next") }

    func navStepPrev() { navStep("nav.step_through.prev") }

    private func navStep(_ method: String) {
        guard let navigation = state.phase.navigation,
              let res = navCall(method, ["now_ms": timestamp()]),
              let nextNav = res.nav else { return }
        liveNav = nextNav
        var steppedWalk = liveWalk ?? navigation.walk
        steppedWalk.progressM = min(max(nextNav.progressM, 0), steppedWalk.totalM)
        steppedWalk.playing = false
        liveWalk = steppedWalk
        hudPublishAccumS = 0
        dispatchCues(from: nextNav)
        scrub(to: steppedWalk.progressM, forcePublish: true)
    }

    func confirmFloor(_ levelId: String) {
        guard state.phase.navigation != nil else { return }
        let ts = timestamp()
        if state.tripRecordingEnabled {
            tripRecorder?.recordConfirmFloor(levelId: levelId, timestamp: ts)
        }
        guard let res = confirmNavFloor(levelId, nowMs: ts) else { return }
        applyNavReplanResponse(res)
        mapCall("map.set_floor", ["level_id": levelId])
        followedLevel = levelId
    }

    /// `nav.confirm_floor`, or nil when the core could not place the traveller on that floor
    /// (no walkable node near them there, or no position at all). Position, trip and route are
    /// then unchanged, so neither is the map: the Fix sheet asks for a landmark or a new pin.
    private func confirmNavFloor(_ levelId: String, nowMs: Int64) -> NavResponse? {
        do {
            return try KnzJSON.decode(NavResponse.self, mirrored("nav.confirm_floor", ["level_id": levelId, "now_ms": nowMs]))
        } catch {
            openFixSheet()
            return nil
        }
    }

    /// 1-tap `"Arrived on {floor}"` confirmation during vertical transitions or browse-mode `suggested_level_id`:
    /// locks the floor via `position.confirm_floor`, records the confirmation, and advances nav state if navigating.
    func confirmArrivedFloor(_ levelId: String) {
        let ts = timestamp()
        if state.tripRecordingEnabled {
            tripRecorder?.recordConfirmFloor(levelId: levelId, timestamp: ts)
        }
        let payload: [String: Any] = ["level_id": levelId, "timestamp_ms": ts]
        if let raw = try? mirrored("position.confirm_floor", payload),
           let posResult = try? KnzJSON.decode(PositionResult.self, raw) {
            recordFieldTraceUserFix(kind: "confirm_floor", payload: payload)
            applyPositionResult(posResult, forcePublish: true)
            maybeRecordEngineSnapshot(force: true)
        }
        if state.phase.navigation != nil {
            guard let res = confirmNavFloor(levelId, nowMs: timestamp()) else { return }
            applyNavReplanResponse(res)
            mapCall("map.set_floor", ["level_id": levelId])
            followedLevel = levelId
            follow()
        } else {
            mapCall("map.set_floor", ["level_id": levelId])
            toast(Str.positionUpdatedToast)
        }
    }

    // MARK: Fix Sheet, Dialogs, Locate & Compass

    func openFixSheet() {
        let picks = (try? KnzJSON.decode(QuickPicksResult.self, session.call("position.quick_picks", "")))?.picks ?? []
        state.quickPicks = picks
        state.noPositionDialogOpen = false
        state.fixSheetOpen = true
    }

    func closeFixSheet() {
        state.fixSheetOpen = false
    }

    func dismissNoPositionDialog() {
        state.noPositionDialogOpen = false
    }

    func openZoneDialog() {
        state.zoneDialogOpen = true
    }

    func dismissZoneDialog() {
        state.zoneDialogOpen = false
    }

    /// "Clear location" in the Fix Location sheet: asks before the fix is dropped.
    func requestClearPosition() {
        state.fixSheetOpen = false
        state.clearPositionConfirmOpen = true
    }

    func dismissClearPositionConfirm() {
        state.clearPositionConfirmOpen = false
    }

    func confirmClearPosition() {
        state.clearPositionConfirmOpen = false
        clearPosition()
    }

    /// Clears the current position (`position.reset`) so no-position honesty UX takes over cleanly.
    func clearPosition() {
        forgetPosition()
        recordFieldTraceUserFix(kind: "clear", payload: [:])
    }

    /// Drops the position fix without it being the traveller's doing.
    private func forgetPosition() {
        _ = try? mirrored("position.reset", [:] as [String: Any])
        hereIsSynthetic = false
        liveHere = nil
        followedLevel = nil
        var s = state
        s.here = nil
        s.zoneDialogOpen = false
        let lang = s.lang
        switch s.phase {
        case .results(var res):
            res.results = res.results.map { poi -> Poi in
                var stripped = poi
                stripped.walkS = nil
                stripped.walkM = nil
                return stripped
            }.sorted { $0.name.get(lang) < $1.name.get(lang) }
            s.phase = .results(res)
        case .search(let q, let items, let purpose):
            let stripped = items.map { poi -> Poi in
                var copy = poi
                copy.walkS = nil
                copy.walkM = nil
                return copy
            }.sorted { $0.name.get(lang) < $1.name.get(lang) }
            s.phase = .search(query: q, results: stripped, purpose: purpose)
        default:
            break
        }
        state = s
        maybeRecordEngineSnapshot(force: true)
        if let preview = state.phase.preview, preview.origin == .currentLocation || preview.destination == .currentLocation {
            replanPreview(preview)
        }
    }

    /// Locate button (`Str.locate`):
    /// - During navigation: resumes following the traveller.
    /// - With a position fix: switches to the traveller's floor and flies the camera there.
    /// - Without a position fix: opens the No-position action-choice dialog ("Pick where I am").
    func locate() {
        if state.phase.navigation != nil {
            setFollowing(true)
            return
        }
        guard let here = liveHere ?? state.here else {
            state.noPositionDialogOpen = true
            return
        }
        if let level = here.levelId {
            mapCall("map.set_floor", ["level_id": level])
        }
        if here.xyz.count >= 2 {
            mapCall("map.fly_to", ["east": here.xyz[0], "north": here.xyz[1], "span_m": 60.0])
        }
    }

    /// Compass button (`Str.northUp`): calls `map.reset_north` and shows subtle feedback.
    ///
    /// `is3D` is the mode the map shows now: a two-finger tilt can enter 3D without the 2D/3D button.
    /// While navigating the camera keeps following the traveller, but north up: `follow()` stops sending
    /// a bearing until Locate or Recenter asks for heading-up again.
    func resetNorth(is3D: Bool? = nil) {
        if let is3D { threeD = is3D }
        mapCall("map.reset_north", [:])
        var s = state
        s.cameraAzimuthRad = threeD ? Self.restAzimuth3D : 0.0
        if case .navigating(var navigation) = s.phase {
            navigation.headingUp = false
            s.phase = .navigating(navigation)
        }
        state = s
        toast(Str.northUpShort)
    }

    /// Tracks incremental azimuth deltas from two-finger twist gestures.
    func onGestureAzimuthDelta(_ dAzimuthRad: Double) {
        guard dAzimuthRad.isFinite && dAzimuthRad != 0 else { return }
        state.cameraAzimuthRad = Self.wrapAngleRad(state.cameraAzimuthRad + dAzimuthRad)
    }

    func applyQuickPick(_ pick: QuickPick) {
        let ts = timestamp()
        var payload: [String: Any] = ["timestamp_ms": ts]
        if let poiId = pick.poiId, !poiId.isBlank {
            payload["poi_id"] = poiId
        } else {
            payload["node_id"] = pick.nodeId
        }
        guard let raw = try? mirrored("position.quick_pick", payload),
              let result = try? KnzJSON.decode(PositionResult.self, raw) else { return }
        recordFieldTraceUserFix(kind: "quick_pick", payload: payload)
        if state.tripRecordingEnabled {
            tripRecorder?.recordPin(levelId: result.estimate?.levelId ?? pick.levelId, timestamp: ts)
        }
        pauseLiveWalkForManualFix(rebasedProgressM: result.routeProgress?.progressM)
        state.fixSheetOpen = false
        state.noPositionDialogOpen = false
        followedLevel = nil
        applyPositionResult(result, forcePublish: true)
        maybeRecordEngineSnapshot(force: true)
        if let preview = state.phase.preview, preview.needsOrigin {
            replanPreview(preview)
        }
        syncSensorsForNavigation()
        toast(Str.positionUpdatedToast)
    }

    /// Resolves a scanned anchor URL (`https://`, `knznav://`, `stanavi://`) or bare typed sign code
    /// (`A3`, `EV-2`, `B1-N4`) through `position.scan_anchor`, locking floor & position and routing to
    /// `to` if the URL specifies a destination POI in the loaded station.
    @discardableResult
    func scanAnchor(_ payload: String, asCode: Bool = false) -> Bool {
        let trimmed = payload.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        let ts = timestamp()
        var req: [String: Any] = ["timestamp_ms": ts]
        if asCode && !trimmed.contains("://") {
            req["code"] = trimmed
        } else {
            req["payload"] = trimmed
        }
        if let currentLevel = (liveHere ?? state.here)?.levelId, !currentLevel.isBlank {
            req["current_level_id"] = currentLevel
        }
        guard let raw = try? mirrored("position.scan_anchor", req),
              let result = try? KnzJSON.decode(PositionResult.self, raw),
              let est = result.estimate else { return false }
        recordFieldTraceUserFix(kind: "scan_anchor", payload: req)
        if state.tripRecordingEnabled {
            tripRecorder?.recordPin(levelId: est.levelId ?? result.anchor?.levelId ?? "", timestamp: ts)
        }
        pauseLiveWalkForManualFix(rebasedProgressM: result.routeProgress?.progressM)
        var s = state
        s.fixSheetOpen = false
        s.noPositionDialogOpen = false
        if var navigation = s.phase.navigation {
            navigation.manualPeek = false
            s.phase = .navigating(navigation)
        }
        state = s
        followedLevel = nil
        applyPositionResult(result, forcePublish: true)
        maybeRecordEngineSnapshot(force: true)
        if state.phase.navigation == nil {
            if let level = est.levelId, !level.isBlank {
                mapCall("map.set_floor", ["level_id": level])
            }
            if est.xyz.count >= 2 {
                mapCall("map.fly_to", ["east": est.xyz[0], "north": est.xyz[1], "span_m": 60.0])
            }
        }
        if let preview = state.phase.preview, preview.needsOrigin {
            replanPreview(preview)
        }
        syncSensorsForNavigation()
        toast(Str.positionUpdatedToast)
        let toPoiId = (result.to ?? result.anchor?.to)?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let toPoiId, !toPoiId.isEmpty,
           let dest = state.pois.first(where: { $0.poiId == toPoiId }) {
            directions(to: dest)
        }
        return true
    }

    /// Deep-link entry point for incoming `https://` Universal Links and `knznav://`/`stanavi://` URIs.
    @discardableResult
    func handleIncomingAnchorUrl(_ url: String) -> Bool {
        let trimmed = url.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        if state.station == nil {
            pendingAnchorUrl = trimmed
            return false
        }
        return scanAnchor(trimmed)
    }

    func confirmZone(paid: Bool) {
        let ts = timestamp()
        let payload: [String: Any] = ["paid": paid, "timestamp_ms": ts]
        guard let raw = try? mirrored("position.confirm_zone", payload),
              let result = try? KnzJSON.decode(PositionResult.self, raw) else { return }
        recordFieldTraceUserFix(kind: "confirm_zone", payload: payload)
        state.fixSheetOpen = false
        state.zoneDialogOpen = false
        followedLevel = nil
        applyPositionResult(result, forcePublish: true)
        maybeRecordEngineSnapshot(force: true)
        toast(Str.zoneConfirmedToast)
    }

    func startMapTeleportFromFixSheet() {
        pauseLiveWalkForManualFix()
        var s = state
        s.fixSheetOpen = false
        s.teleportArmed = true
        if var navigation = s.phase.navigation, let w = liveWalk {
            navigation.walk = w
            s.phase = .navigating(navigation)
        }
        state = s
        syncSensorsForNavigation()
    }

    private func pauseLiveWalkForManualFix(rebasedProgressM: Double? = nil) {
        guard let navigation = state.phase.navigation else { return }
        var pausedWalk = liveWalk ?? navigation.walk
        pausedWalk.playing = false
        if let rebasedProgressM {
            pausedWalk.progressM = min(max(rebasedProgressM, 0), pausedWalk.totalM)
        }
        liveWalk = pausedWalk
    }

    /// Takes the reroute on offer; on a blocked trip, "Try again" from where the traveller is.
    func acceptReroute() {
        guard state.phase.navigation != nil,
              let res = navCall("nav.reroute.accept", ["now_ms": timestamp()]) else { return }
        applyNavReplanResponse(res)
        if res.refused, res.nav?.phase.isBlocked == true {
            toast(res.outcome == "step_free_blocked_by_outage" ? Str.stepFreeBlockedNav : Str.noRouteGeneric)
        }
    }

    func dismissReroute() {
        guard state.phase.navigation != nil,
              let res = navCall("nav.reroute.decline", ["now_ms": timestamp()]),
              let nextNav = res.nav else { return }
        liveNav = nextNav
        if var nav = state.phase.navigation {
            nav.nav = nextNav
            state.phase = .navigating(nav)
        }
        dispatchCues(from: nextNav)
    }

    func confirmArrival() {
        guard var navigation = state.phase.navigation,
              let res = navCall("nav.confirm_arrival", ["now_ms": timestamp()]),
              let nextNav = res.nav else { return }
        liveNav = nextNav
        var doneWalk = liveWalk ?? navigation.walk
        doneWalk.progressM = doneWalk.totalM
        doneWalk.playing = false
        liveWalk = doneWalk
        navigation.walk = doneWalk
        navigation.nav = nextNav
        state.phase = .navigating(navigation)
        dispatchCues(from: nextNav)
    }

    /// Switches route profile or `preferIndoor` mid-trip via `nav.set_options`.
    /// Preserves ADR-05: if step-free is blocked by an outage or no route satisfies the request,
    /// the active trip and profile stay intact.
    func setNavOptions(profile: RouteProfile? = nil, preferIndoor: Bool? = nil) {
        guard let navigation = state.phase.navigation else { return }
        var payload: [String: Any] = ["now_ms": timestamp()]
        if let profile { payload["profile"] = profile.rawValue }
        if let preferIndoor { payload["prefer_indoor"] = preferIndoor }
        guard let res = navCall("nav.set_options", payload) else { return }
        if let outcome = res.outcome, outcome != "route" {
            let hadStepFreeHaptic = res.nav?.cues.contains(where: { $0.haptic == "step_free_blocked" }) == true
            if let nextNav = res.nav {
                liveNav = nextNav
                if var cur = state.phase.navigation {
                    cur.nav = nextNav
                    state.phase = .navigating(cur)
                }
                dispatchCues(from: nextNav)
            }
            if outcome == "step_free_blocked_by_outage" && !hadStepFreeHaptic {
                pulseStepFreeBlocked()
            }
            toast(outcome == "step_free_blocked_by_outage" ? Str.stepFreeBlockedNav : Str.noRouteGeneric)
            return
        }
        applyNavReplanResponse(res, newProfile: profile ?? navigation.profile, newPreferIndoor: preferIndoor ?? navigation.preferIndoor)
    }

    /// Blocks the active transition or upcoming connector asset and reroutes mid-trip via `route.reroute_avoiding`.
    func blockCurrentConnector() {
        let s = state
        guard let navigation = s.phase.navigation else { return }
        let nav = liveNav ?? navigation.nav
        let steps = navigation.plan.guidance?.steps ?? []
        let startIdx = min(max(nav?.stepIndex ?? 0, 0), steps.count)
        let assetId = nav?.transition?.assetId ?? steps.dropFirst(startIdx).first { ($0.assetId?.isBlank == false) }?.assetId
        guard let assetId else { return }

        guard let from = positionPayload(liveHere ?? s.here),
              let to = endpointPayload(navigation.destination, s) else { return }
        let floorName = { (levelId: String?) -> String in
            s.station?.levels.first { $0.levelId == levelId }?.shortName ?? "—"
        }
        let originLabel = RouteEndpoint.currentLocation.l10n(floorName: floorName)
        let destLabel = navigation.destination.l10n(floorName: floorName)
        let request: [String: Any] = [
            "from": from,
            "to": to,
            "profile": navigation.profile.rawValue,
            "prefer_indoor": navigation.preferIndoor,
            "now_unix_ms": now(),
            "guidance": true,
            "labels": [
                "origin": ["ja": originLabel.ja, "en": originLabel.en],
                "destination": ["ja": destLabel.ja, "en": destLabel.en],
            ],
        ]
        guard let raw = try? mirrored("route.reroute_avoiding", ["asset_id": assetId, "request": request]),
              let plan = try? KnzJSON.decode(RoutePlan.self, raw) else { return }

        if plan.outcome == "step_free_blocked_by_outage" || plan.outcome == "no_route" {
            stopLiveSensorsAndRecording()
            resetGuidance()
            if plan.outcome == "step_free_blocked_by_outage" {
                pulseStepFreeBlocked()
            }
            // Rust's `finish()` already ended the active trip and cleared `guided`/`route`/`trip`.
            // Exit navigation cleanly so no dead `nav.*` calls remain, and surface the honest refusal in Preview.
            let finalHere = liveHere ?? state.here
            liveWalk = nil
            liveProgress = nil
            liveNav = nil
            liveHere = nil
            followedLevel = nil
            hudPublishAccumS = 0
            navTickAccumS = 0
            returnToResults = nil
            returnToMySpots = false
            previewMoved = false
            clearRoute()
            var nextState = state
            if let finalHere { nextState.here = finalHere }
            if navigation.destination.isSamePlace(as: .currentLocation) {
                nextState.phase = .browse
            } else {
                nextState.phase = .preview(
                    RoutePreview(
                        origin: .currentLocation,
                        destination: navigation.destination,
                        profile: navigation.profile,
                        preferIndoor: navigation.preferIndoor,
                        options: [navigation.profile: plan]
                    )
                )
            }
            state = nextState
            showStationPlan()
            syncMarkers()
            syncResultSet()
            toast(plan.outcome == "step_free_blocked_by_outage" ? Str.stepFreeBlockedNav : Str.noRouteGeneric)
        } else if plan.isRoute, let guidance = plan.guidance {
            let refreshedNav = navCall("nav.state", [:])?.nav
            applyNavReplanResponse(
                NavResponse(nav: refreshedNav, outcome: plan.outcome, guidance: guidance),
                newPlan: plan
            )
            followedLevel = nil
            follow()
        }
    }

    /// Peeks a floor leg from the compact trip strip during active navigation (enters `ManualPeek`).
    func peekRouteFloor(legIndex: Int, levelId: String) {
        guard var navigation = state.phase.navigation else { return }
        navigation.following = false
        navigation.manualPeek = true
        state.phase = .navigating(navigation)
        mapCall("map.show_route_floor", ["leg_index": legIndex])
        if !levelId.isBlank {
            mapCall("map.set_floor", ["level_id": levelId])
        }
    }

    private func applyNavReplanResponse(
        _ res: NavResponse,
        newProfile: RouteProfile? = nil,
        newPreferIndoor: Bool? = nil,
        newPlan: RoutePlan? = nil
    ) {
        if let nextNav = res.nav { liveNav = nextNav }
        var s = state
        guard var cur = s.phase.navigation else { return }
        if let newProfile { cur.profile = newProfile }
        if let newPreferIndoor {
            cur.preferIndoor = newPreferIndoor
            s.preferIndoor = newPreferIndoor
        }
        if let newPlan { cur.plan = newPlan }
        if let newGuidance = res.guidance {
            cur.plan.guidance = newGuidance
            let priorWalk = liveWalk ?? cur.walk
            let updatedWalk = DemoWalk(
                progressM: min(max(res.nav?.progressM ?? 0, 0), newGuidance.totalM),
                totalM: newGuidance.totalM,
                playing: priorWalk.playing,
                speed: priorWalk.speed
            )
            liveWalk = updatedWalk
            cur.walk = updatedWalk
            cur.resolvedOrigin = resolveNavOrigin(.currentLocation, here: liveHere ?? s.here)
        } else if let w = liveWalk {
            cur.walk = w
        }
        if let n = res.nav { cur.nav = n }
        if res.guidance != nil, let revision = res.routeRevision { cur.routeRevision = revision }
        s.phase = .navigating(cur)
        state = s
        syncRouteRevision(res.routeRevision, guidance: nil, progressM: res.nav?.progressM)
        refreshRouteWarnings(announceAdded: true)
        dispatchCues(from: res.nav)
    }

    /// Follows core's report on an offline overlay it applied (`SideloadStore.acceptOverlayReporting`).
    /// An overlay that cut the trip's route replaced it (a detour) or withdrew it (ADR-05: blocked),
    /// and only this report carries the trip's `route_updated` or `step_free_blocked` cue about it:
    /// the next fix or tick clears it. Call it on the main actor, once the store has let go of its
    /// lock, on the controller of the session the overlay went to.
    ///
    /// A report about a route the trip has since left is dropped, and an older trip state never
    /// replaces a newer one. A cue already given (by its `cue_seq`) is not given again.
    func applyOverlayReport(_ raw: String) {
        guard let cur = state.phase.navigation,
              let report = try? KnzJSON.decode(NavResponse.self, raw),
              // Without a revision the overlay left the route alone: there is nothing to follow.
              let revision = report.routeRevision else { return }
        let shown = cur.routeRevision
        if let shown, revision < shown { return }
        if revision != shown {
            // What was being said is about the route the overlay replaced.
            onCancelSpeech()
            syncRouteRevision(revision, guidance: report.guidance, progressM: report.nav?.progressM)
        }
        let shownNav = liveNav ?? cur.nav
        if let nextNav = report.nav, shownNav.map({ nextNav.seq >= $0.seq }) ?? true,
           var navigation = state.phase.navigation {
            liveNav = nextNav
            navigation.nav = nextNav
            state.phase = .navigating(navigation)
        }
        refreshRouteWarnings(announceAdded: true)
        dispatchCues(from: report.nav)
    }

    /// Reads what the active route cannot vouch for (`route.warnings`) into the trip. With
    /// `announceAdded`, a screen reader hears each warning the trip did not show before.
    /// The screen calls it every `warningsRefreshIntervalS` while a trip is open, so outage
    /// data going stale shows up whether or not anything else changes.
    func refreshRouteWarnings(announceAdded: Bool = true) {
        guard var navigation = state.phase.navigation else { return }
        let next: RouteWarnings
        do {
            next = try KnzJSON.decode(RouteWarnings.self, session.call("route.warnings", KnzJSON.encode(["now_unix_ms": now()])))
        } catch let error as KnzError where error.code == "no_active_route" {
            // The core has no route any more: nothing is left to warn about.
            next = RouteWarnings()
        } catch {
            return
        }
        guard next != navigation.warnings else { return }
        let added = next.added(since: navigation.warnings)
        navigation.warnings = next
        state.phase = .navigating(navigation)
        guard announceAdded, isScreenReaderActive() else { return }
        let lang = state.lang
        for text in added {
            onAnnounce(text.get(lang), lang.code, .polite)
        }
    }

    /// Keeps `plan.guidance` on the route the core follows. Every reply that replaced the route
    /// carries its `guidance`; one whose revision moved without it (an overlay refresh read
    /// elsewhere) is caught up through `nav.guidance`.
    private func syncRouteRevision(_ revision: Int64?, guidance: Guidance?, progressM: Double?) {
        guard let revision, let navigation = state.phase.navigation, navigation.routeRevision != revision else { return }
        if let guidance {
            adoptGuidance(guidance, revision: revision, progressM: progressM)
        } else {
            // A failed read leaves what is shown; a null answer means the core withdrew the route.
            guard let caughtUp = try? KnzJSON.decode(NavResponse.self, mirrored("nav.guidance", nil)) else { return }
            if let replacement = caughtUp.guidance {
                adoptGuidance(replacement, revision: revision, progressM: progressM)
            } else {
                withdrawGuidance(revision: revision)
            }
        }
        // The warnings describe the route the core holds now: the replacement's, or none.
        refreshRouteWarnings(announceAdded: true)
    }

    /// The core withdrew the route (ADR-05: the trip is `blocked`, no step-free way is left):
    /// drop its steps, directions and walk, and silence what was being said about it. The trip,
    /// its destination and the traveller's position stay for the route that replaces it.
    private func withdrawGuidance(revision: Int64) {
        guard var navigation = state.phase.navigation else { return }
        // Stopped where it was, never "arrived": the walk belongs to the withdrawn route.
        var walk = liveWalk ?? navigation.walk
        walk.playing = false
        liveWalk = walk
        liveProgress = nil
        onCancelSpeech()
        navigation.plan.guidance = nil
        navigation.walk = walk
        navigation.progress = nil
        navigation.routeRevision = revision
        navigation.manualPeek = false
        state.phase = .navigating(navigation)
    }

    /// Swaps the trip's guidance for `guidance`: map ribbon, banner steps, follow heading and the
    /// "block this elevator" step all read `plan.guidance`.
    private func adoptGuidance(_ guidance: Guidance, revision: Int64?, progressM: Double?) {
        guard var navigation = state.phase.navigation else { return }
        navigation.plan.guidance = guidance
        if let revision { navigation.routeRevision = revision }
        let priorWalk = liveWalk ?? navigation.walk
        let walk = DemoWalk(
            progressM: min(max(progressM ?? 0, 0), guidance.totalM),
            totalM: guidance.totalM,
            playing: priorWalk.playing,
            speed: priorWalk.speed
        )
        liveWalk = walk
        navigation.walk = walk
        state.phase = .navigating(navigation)
    }

    /// `nav.start` replanned a preview that had gone stale (an outage, or other constraints) and
    /// found no route: stay in the preview, say why, and show the refusal the planner gives now.
    private func refuseStaleStart(_ started: NavResponse?, preview: RoutePreview) {
        liveWalk = nil
        liveNav = nil
        if started?.outcome == "step_free_blocked_by_outage" {
            pulseStepFreeBlocked()
            toast(Str.stepFreeBlockedNav)
        }
        replanPreview(preview)
    }

    /// 全体 / 進行方向: the whole route, or back to following the traveller heading-up.
    func setFollowing(_ following: Bool) {
        guard var navigation = state.phase.navigation else { return }
        navigation.following = following
        if following {
            navigation.manualPeek = false
            navigation.headingUp = true
        }
        state.phase = .navigating(navigation)
        if following {
            followedLevel = nil
            follow()
        } else {
            mapCall("map.frame_route", nil)
        }
    }

    /// The user moved the map by hand: a preview stops re-framing, navigation stops following, until asked again.
    func onUserGesture() {
        if state.phase.preview != nil { previewMoved = true }
        guard var navigation = state.phase.navigation, navigation.following else { return }
        navigation.following = false
        state.phase = .navigating(navigation)
    }

    /// Ends the trip: on arrival, smoothly eases out to browse over 800 ms preserving
    /// destination floor, 2D/3D mode, and heading; mid-trip cancel returns to 2D station plan
    /// and offers a 5 s "Route ended · Undo" toast that cleanly restores the session.
    func endNav() {
        guard let nav = state.phase.navigation else { return }
        let wasArrived = nav.arrived || liveNav?.phase.isArrived == true
        let finalHere = liveHere ?? state.here
        let arrivedTarget = wasArrived ? arrivalTarget(of: nav, finalHere: finalHere) : nil
        let snapshot: EndedNavSnapshot? = wasArrived
            ? nil
            : EndedNavSnapshot(
                navigation: nav,
                walk: liveWalk ?? nav.walk,
                here: finalHere,
                progress: liveProgress ?? nav.progress,
                nav: liveNav ?? nav.nav
            )
        teardownNavigation(finalHere: finalHere)
        endedNavSnapshot = snapshot
        if let target = arrivedTarget {
            exitToBrowseAtArrival(levelId: target.levelId, east: target.east, north: target.north)
        } else {
            showStationPlan()
            if snapshot != nil {
                toast(
                    Str.routeEnded,
                    actionLabel: Str.undo,
                    action: .undoEndNav,
                    durationMs: Self.undoToastDurationMs
                )
            }
        }
        syncMarkers()
        syncResultSet()
        maybeRecordEngineSnapshot(force: true)
    }

    private func resolveNavOrigin(_ origin: RouteEndpoint, here: Estimate?) -> RouteEndpoint {
        guard case .currentLocation = origin,
              let here,
              here.xyz.count >= 2,
              let levelId = here.levelId else {
            return origin
        }
        return .picked(
            PickedPoint(
                x: here.xyz[0],
                y: here.xyz[1],
                levelId: levelId,
                floorShortName: here.floorShortName
            )
        )
    }

    /// Restores the navigation session captured by the most recent mid-trip `endNav()` (5 s Undo window).
    func undoEndNav() {
        guard let snap = endedNavSnapshot else { return }
        endedNavSnapshot = nil
        resetGuidance()
        let s = state
        let replanOrigin: RouteEndpoint = s.liveSensorsEnabled
            ? .currentLocation
            : snap.navigation.resolvedOrigin
        let replanned = plan(
            from: replanOrigin,
            to: snap.navigation.destination,
            profile: snap.navigation.profile,
            preferIndoor: snap.navigation.preferIndoor,
            guidance: true
        )
        guard let restoredPlan = replanned,
              restoredPlan.isRoute,
              let restoredGuidance = restoredPlan.guidance else {
            // Re-plan failed (e.g. an asset outage now blocks the route): abort Undo cleanly
            // instead of entering `.navigating` without an active Rust route.
            toast(replanned?.outcome == "step_free_blocked_by_outage" ? Str.stepFreeBlockedNav : Str.noRouteGeneric)
            return
        }

        clearSelection()
        let restoredTotalM = restoredGuidance.totalM
        let mustRebase = s.liveSensorsEnabled || restoredTotalM < snap.walk.totalM - 0.5
        let restoredWalk: DemoWalk
        if mustRebase {
            restoredWalk = DemoWalk(
                progressM: 0,
                totalM: restoredTotalM,
                playing: s.liveSensorsEnabled ? false : snap.walk.playing,
                speed: s.walkSpeed
            )
        } else {
            restoredWalk = DemoWalk(
                progressM: min(max(snap.walk.progressM, 0), restoredTotalM),
                totalM: restoredTotalM,
                playing: snap.walk.playing,
                speed: s.walkSpeed
            )
        }
        let restoredProgress: RouteProgress? = mustRebase ? nil : snap.progress

        followedLevel = nil
        hudPublishAccumS = 0
        navTickAccumS = 0
        liveWalk = restoredWalk
        // Live mode routes from where the traveller is now; the ended trip's fix may be older, or the demo's.
        liveHere = s.liveSensorsEnabled ? s.here : snap.here ?? s.here
        liveProgress = restoredProgress

        let reply = navCall("nav.start", [
            "mode": "live",
            "locale": s.lang.code,
            "voice": effectiveVoiceMode(),
            "profile": snap.navigation.profile.rawValue,
            "prefer_indoor": snap.navigation.preferIndoor,
            "demo_speed": s.walkSpeed,
            "now_ms": timestamp(),
        ])
        guard let started = reply, !started.refused else {
            // The core found no route to restore, or could not start it: nothing is left to undo to.
            liveWalk = nil
            liveProgress = nil
            liveNav = nil
            liveHere = nil
            clearRoute()
            syncMarkers()
            let blocked = reply?.outcome == "step_free_blocked_by_outage"
            if blocked { pulseStepFreeBlocked() }
            toast(blocked ? Str.stepFreeBlockedNav : Str.noRouteGeneric)
            return
        }
        liveNav = started.nav ?? (mustRebase ? nil : snap.nav)

        var restored = snap.navigation
        restored.plan = restoredPlan
        restored.warnings = restoredPlan.warnings
        restored.walk = restoredWalk
        restored.progress = restoredProgress
        restored.nav = liveNav
        if mustRebase {
            restored.resolvedOrigin = resolveNavOrigin(replanOrigin, here: liveHere)
        }

        var nextState = state
        nextState.phase = .navigating(restored)
        nextState.toast = nil
        state = nextState
        syncRouteRevision(started.routeRevision, guidance: started.guidance, progressM: started.nav?.progressM)
        refreshRouteWarnings(announceAdded: false)

        setMode(threeD: true)
        syncMarkers()
        syncResultSet()
        if s.isDemo {
            scrub(to: restoredWalk.progressM, forcePublish: true)
        }
        if !restoredWalk.playing && s.isDemo && liveNav?.phase.isArrived != true {
            if let paused = navCall("nav.pause", ["now_ms": timestamp()])?.nav {
                liveNav = paused
                if var curNav = state.phase.navigation {
                    curNav.nav = paused
                    state.phase = .navigating(curNav)
                }
            }
        }
        syncSensorsForNavigation()
        if restored.following {
            follow()
        } else {
            mapCall("map.frame_route", nil)
        }
    }

    /// Finishes an arrived trip and opens the destination POI's detail sheet without resetting camera mode/heading.
    func openArrivedDetails() {
        guard let nav = state.phase.navigation,
              case .place(let poi) = nav.destination else { return }
        let finalHere = liveHere ?? state.here
        endedNavSnapshot = nil
        teardownNavigation(finalHere: finalHere)
        selectPoi(poi.poiId)
        syncMarkers()
        syncResultSet()
    }

    private func teardownNavigation(finalHere: Estimate?) {
        stopLiveSensorsAndRecording()
        resetGuidance()
        if liveNav != nil {
            _ = navCall("nav.end", ["now_ms": timestamp()])
        }
        liveWalk = nil
        liveProgress = nil
        liveNav = nil
        hudPublishAccumS = 0
        navTickAccumS = 0
        returnToResults = nil
        returnToMySpots = false
        clearRoute()
        var s = state
        if let finalHere { s.here = finalHere }
        s.fixSheetOpen = false
        s.teleportArmed = false
        s.phase = .browse
        state = s
        liveHere = nil
    }

    private func arrivalTarget(of nav: Navigation, finalHere: Estimate?) -> (levelId: String?, east: Double?, north: Double?) {
        let destPoint = nav.plan.guidance?.points.last
        let destStepLevel = nav.plan.guidance?.steps.last?.levelId
        let destEndpointLevel: String?
        let destEndpointEast: Double?
        let destEndpointNorth: Double?
        switch nav.destination {
        case .place(let poi):
            destEndpointLevel = poi.levelId
            destEndpointEast = poi.xyz.count > 0 ? poi.xyz[0] : nil
            destEndpointNorth = poi.xyz.count > 1 ? poi.xyz[1] : nil
        case .picked(let point):
            destEndpointLevel = point.levelId
            destEndpointEast = point.x
            destEndpointNorth = point.y
        case .currentLocation:
            destEndpointLevel = nil
            destEndpointEast = nil
            destEndpointNorth = nil
        }
        let arrivalLevelId = nav.nav?.arrival?.level.levelId.isBlank == false ? nav.nav?.arrival?.level.levelId : nil
        let levelId = arrivalLevelId
            ?? finalHere?.levelId
            ?? destStepLevel
            ?? destEndpointLevel
        let east = (finalHere?.xyz.count ?? 0) > 0 ? finalHere?.xyz[0] : ((destPoint?.xyz.count ?? 0) > 0 ? destPoint?.xyz[0] : destEndpointEast)
        let north = (finalHere?.xyz.count ?? 0) > 1 ? finalHere?.xyz[1] : ((destPoint?.xyz.count ?? 0) > 1 ? destPoint?.xyz[1] : destEndpointNorth)
        return (levelId: levelId, east: east, north: north)
    }

    /// Smooth 800 ms exit-to-browse on arrival: preserves the destination floor,
    /// current 2D/3D view mode, and current compass heading while easing out to a
    /// comfortable browse span centered on the arrived location (instant snap under
    /// reduced motion).
    private func exitToBrowseAtArrival(levelId: String?, east: Double?, north: Double?) {
        clearSelection()
        if let levelId { mapCall("map.set_floor", ["level_id": levelId]) }
        var payload: [String: Any] = [
            "span_m": Self.arrivalExitSpanM,
            "duration_ms": Self.arrivalExitDurationMs,
        ]
        if let east, east.isFinite { payload["east"] = east }
        if let north, north.isFinite { payload["north"] = north }
        mapCall("map.fly_to", payload)
    }

    /// The plain station view a route leaves behind: no selection, the traveller's storey, in plan, north up, framed whole.
    /// The storey is the traveller's, not whichever one the map was left on: once the user takes the map
    /// (a gesture, the floor rail, the overview) nothing follows the traveller across floors any more.
    private func showStationPlan() {
        // Nothing stays picked out: a trip's destination, or the place a preview was for.
        clearSelection()
        if let level = state.here?.levelId { mapCall("map.set_floor", ["level_id": level]) }
        setMode(threeD: false)
        // set_mode is a no-op when the map is already in 2D, so undo heading-up and any tilt explicitly.
        mapCall("map.fly_to", ["azimuth_rad": 0.0, "tilt_rad": 0.0])
        mapCall("map.frame_station", [:])
    }

    /// Moves the traveller along the route: the demo walk, or the demo controls. The fix it makes is
    /// synthetic, so never in live mode.
    private func scrub(to progressM: Double, forcePublish: Bool) {
        guard state.isDemo else { return }
        let payload: [String: Any] = ["progress_m": progressM, "timestamp_ms": timestamp()]
        let result: PositionResult
        do {
            result = try KnzJSON.decode(PositionResult.self, mirrored("position.scrub", payload))
        } catch let error as KnzError where error.code == "no_active_route" {
            // The core withdrew the route in a reply this controller never read (a blocked trip):
            // catch up now, or a playing walk would keep scrubbing a route that is gone.
            navHeartbeat()
            return
        } catch {
            return
        }
        applyPositionResult(result, forcePublish: forcePublish, synthetic: true)
    }

    private func applyPositionResult(_ result: PositionResult, forcePublish: Bool, synthetic: Bool = false) {
        let prevHere = liveHere ?? state.here
        if let incoming = result.estimate, let prevHere, incoming.seq < prevHere.seq {
            return
        }
        if result.estimate != nil { hereIsSynthetic = synthetic }
        syncRouteRevision(result.routeRevision, guidance: result.guidance, progressM: result.nav?.progressM ?? result.routeProgress?.progressM)
        let prevProgress = liveProgress
        let prevNav = liveNav

        let nextHere = result.estimate ?? prevHere
        let nextProgress = result.routeProgress ?? prevProgress
        let nextNav = result.nav ?? prevNav

        liveHere = nextHere
        liveProgress = nextProgress
        liveNav = nextNav

        let floorChanged = nextHere?.levelId != prevHere?.levelId
        let stepChanged = nextProgress?.stepIndex != prevProgress?.stepIndex
        let navChanged = nextNav.map { navChangedSignificantly(prevNav, $0) } ?? false
        let arrivedNow = nextNav?.phase.isArrived == true && prevNav?.phase.isArrived != true
        let relocatedNow = result.estimate?.relocated == true
        let honestyChanged = nextHere?.zoneAmbiguous != prevHere?.zoneAmbiguous
            || nextHere?.suggestedLevelId != prevHere?.suggestedLevelId
            || nextHere?.floorLocked != prevHere?.floorLocked

        if arrivedNow {
            liveWalk?.playing = false
        }

        if forcePublish || floorChanged || stepChanged || navChanged || arrivedNow || relocatedNow || honestyChanged {
            hudPublishAccumS = 0
            var s = state
            if let nextHere { s.here = nextHere }
            if relocatedNow { s.relocatedSeq += 1 }
            if var navigation = s.phase.navigation {
                if let w = liveWalk { navigation.walk = w }
                if let nextProgress { navigation.progress = nextProgress }
                if let nextNav { navigation.nav = nextNav }
                s.phase = .navigating(navigation)
            }
            state = s
        }
        dispatchCues(from: result.nav)
        follow()
        maybeRecordEngineSnapshot(force: false)
    }

    private func effectiveVoiceMode() -> String {
        CueDispatcher.resolveVoiceMode(pref: state.voicePref, isHeadphones: isHeadphonesConnected())
    }

    private func resetGuidance() {
        cueDispatcher.reset()
        onCancelSpeech()
    }

    private func pulseStepFreeBlocked() {
        if state.hapticsEnabled {
            onHaptic("step_free_blocked")
        }
    }

    private func dispatchCues(from nav: NavState?) {
        guard let nav, !nav.cues.isEmpty else { return }
        let s = state
        let actions = cueDispatcher.dispatch(
            cues: nav.cues,
            progressM: nav.progressM,
            voicePref: s.voicePref,
            isHeadphones: isHeadphonesConnected(),
            prepareTick: s.prepareHaptics,
            screenReaderActive: isScreenReaderActive()
        )
        for action in actions {
            if let haptic = action.haptic, s.hapticsEnabled {
                onHaptic(haptic)
            }
            if let priority = action.announce {
                onAnnounce(action.text, action.lang, priority)
            } else if action.speak {
                onSpeak(action.text, action.lang)
            }
        }
    }

    /// Heading-up camera: centre on the traveller with the way ahead pointing up, on the traveller's storey.
    private func follow() {
        let s = state
        guard let navigation = s.phase.navigation, navigation.following, !navigation.manualPeek, let guidance = navigation.plan.guidance else { return }
        let here = liveHere ?? s.here
        let progress = liveProgress ?? navigation.progress
        let walkProgressM = (liveWalk ?? navigation.walk).progressM
        let at: [Double]
        if let matched = progress?.matchedXyz, matched.count >= 2 {
            at = matched
        } else if let xyz = here?.xyz, xyz.count >= 2 {
            at = xyz
        } else {
            return
        }
        let effectiveProgressM = progress?.progressM ?? walkProgressM
        let liveSensorsDriving = s.liveSensorsEnabled && !((liveWalk ?? navigation.walk).playing)
        let heading: Double?
        if liveSensorsDriving {
            heading = here?.headingDeg ?? followHeadingDeg(guidance, at: effectiveProgressM)
        } else {
            heading = followHeadingDeg(guidance, at: effectiveProgressM) ?? here?.headingDeg
        }
        if let level = here?.levelId, level != followedLevel {
            mapCall("map.set_floor", ["level_id": level])
            followedLevel = level
        }
        var payload: [String: Any] = ["east": at[0], "north": at[1], "span_m": StationController.followSpanM, "follow": true]
        if navigation.headingUp, let heading { payload["azimuth_rad"] = -heading * .pi / 180 }
        mapCall("map.fly_to", payload)
    }

    /// Minimal polyline tangent for follow-camera azimuth before PR-G4 moves camera follow into Rust.
    private func followHeadingDeg(_ guidance: Guidance, at progressM: Double) -> Double? {
        let points = guidance.points
        let cumulative = guidance.cumulativeM
        guard points.count >= 2, cumulative.count == points.count else { return nil }
        var i = 0
        while i < cumulative.count - 2 && cumulative[i + 1] <= progressM { i += 1 }
        while i < points.count - 1 {
            let e0 = points[i].xyz.count > 0 ? points[i].xyz[0] : 0
            let n0 = points[i].xyz.count > 1 ? points[i].xyz[1] : 0
            let e1 = points[i + 1].xyz.count > 0 ? points[i + 1].xyz[0] : 0
            let n1 = points[i + 1].xyz.count > 1 ? points[i + 1].xyz[1] : 0
            if hypot(e1 - e0, n1 - n0) >= 0.5 {
                let deg = atan2(e1 - e0, n1 - n0) * 180 / .pi
                return deg < 0 ? deg + 360 : deg
            }
            i += 1
        }
        return nil
    }

    private func navChangedSignificantly(_ prev: NavState?, _ next: NavState) -> Bool {
        guard let prev else { return true }
        return prev.stepIndex != next.stepIndex
            || prev.phase.kind != next.phase.kind
            || prev.phase.stage != next.phase.stage
            || prev.banner.primary.text != next.banner.primary.text
            || prev.banner.countdownM != next.banner.countdownM
            || prev.banner.tone != next.banner.tone
            || prev.banner.glyph != next.banner.glyph
            || prev.banner.anchorJa != next.banner.anchorJa
            || prev.prompt?.kind != next.prompt?.kind
            || prev.transition?.stage != next.transition?.stage
            || prev.transition?.observedStop != next.transition?.observedStop
    }

    private func navCall(_ method: String, _ payload: [String: Any]?) -> NavResponse? {
        guard let raw = try? mirrored(method, payload) else { return nil }
        return try? KnzJSON.decode(NavResponse.self, raw)
    }

    // MARK: Map controls

    /// The floor rail: shows storey `floor`; while navigating, the camera stops following. In a route
    /// preview's plan, a storey the route is walked on pages to its leg.
    func setFloor(_ floor: Int) {
        onUserGesture()
        if var navigation = state.phase.navigation {
            navigation.following = false
            navigation.manualPeek = true
            state.phase = .navigating(navigation)
        }
        if var preview = state.phase.preview, !preview.floors.isEmpty {
            if let leg = preview.floors.firstIndex(where: { $0.floorIndex == floor }) {
                showRouteLeg(leg)
                return
            }
            preview.leg = nil
            state.phase = .preview(preview)
        }
        mapCall("map.set_floor", ["floor": floor])
        if case .results(let results) = state.phase,
           results.filter.thisFloor,
           let floors = state.station?.floors,
           floors.indices.contains(floor) {
            setResultFilter(results.filter, activeLevelId: floors[floor].canonicalLevelId)
        }
        syncMarkers()
    }

    /// Single floor / All floors in 3D (`map.set_cutaway_mode`); the spread request is kept across both.
    func setCutawayMode(_ mode: CutawayMode) {
        guard mode != state.cutawayMode else { return }
        state.cutawayMode = mode
        mapCall("map.set_cutaway_mode", ["mode": mode.rawValue])
    }

    /// The "All floors" spread the user asked for; the map clamps what it draws to the stack's height.
    func setExplode(_ factor: Double) {
        let k = min(max(factor, 1), FloorRailModel.explodeMaxShort)
        state.explode = k
        mapCall("map.set_explode", ["factor": k])
    }

    /// The 2D / 3D button. A route preview keeps its whole-trip overview in 3D; its plan starts on the
    /// first leg and pages from storey to storey.
    func setMapMode(threeD: Bool) {
        setMode(threeD: threeD)
        if var preview = state.phase.preview, preview.selected?.isRoute == true, !preview.floors.isEmpty {
            if threeD {
                preview.leg = nil
                state.phase = .preview(preview)
                previewMoved = false
                // Cut the building above the route's top storey, not at the leg the plan was paged to:
                // a lower cut would hide the legs walked above it.
                if let top = preview.floors.compactMap(\.floorIndex).max() { mapCall("map.set_floor", ["floor": top]) }
                mapCall("map.frame_route", nil)
            } else {
                showRouteLeg(0)
                return
            }
        }
        syncMarkers()
    }

    private func setMode(threeD: Bool) {
        self.threeD = threeD
        mapCall("map.set_mode", ["mode": threeD ? "oblique_3d" : "plan_2d"])
    }

    // MARK: The demo traveller

    func armTeleport(_ armed: Bool = true) {
        state.teleportArmed = armed
    }

    func resetHome() {
        guard let home = state.homePoiId else { return }
        if seedDemoPosition(at: home) { toast(Str.startPointResetToast) }
    }

    /// Puts the demo traveller at `poiId`: a made-up fix, never one live mode keeps.
    @discardableResult
    private func seedDemoPosition(at poiId: String) -> Bool {
        guard state.isDemo, pin(at: ["poi_id": poiId]) else { return false }
        hereIsSynthetic = true
        return true
    }

    /// Shows `poi` without claiming the traveller is there: its floor, centred.
    private func frameCamera(on poi: Poi) {
        if !poi.levelId.isBlank { mapCall("map.set_floor", ["level_id": poi.levelId]) }
        if poi.xyz.count >= 2 {
            mapCall("map.fly_to", ["east": poi.xyz[0], "north": poi.xyz[1], "span_m": 60.0])
        }
    }

    /// Fixes the traveller at a location (`position.pin`), as the manual Tier 0 input does.
    @discardableResult
    private func pin(at location: [String: Any]) -> Bool {
        let ts = timestamp()
        let payload: [String: Any] = ["at": location, "timestamp_ms": ts]
        guard let result = try? KnzJSON.decode(PositionResult.self, mirrored("position.pin", payload)) else { return false }
        if let estimate = result.estimate {
            recordFieldTraceUserFix(kind: "pin", payload: payload)
            if state.tripRecordingEnabled, let levelId = estimate.levelId {
                tripRecorder?.recordPin(levelId: levelId, timestamp: ts)
            }
            if state.phase.navigation != nil {
                pauseLiveWalkForManualFix(rebasedProgressM: result.routeProgress?.progressM)
                followedLevel = nil
                applyPositionResult(result, forcePublish: true)
                maybeRecordEngineSnapshot(force: true)
                syncSensorsForNavigation()
            } else {
                hereIsSynthetic = false
                liveHere = estimate
                var s = state
                s.here = estimate
                if estimate.relocated { s.relocatedSeq += 1 }
                state = s
                maybeRecordEngineSnapshot(force: true)
                if let preview = state.phase.preview, preview.needsOrigin {
                    replanPreview(preview)
                }
            }
        }
        return result.estimate != nil
    }

    func consumeToast(_ id: Int) {
        if state.toast?.id == id {
            if state.toast?.action == .undoEndNav {
                endedNavSnapshot = nil
            }
            state.toast = nil
        }
    }

    private func toast(
        _ text: L10n,
        actionLabel: L10n? = nil,
        action: ToastAction? = nil,
        durationMs: Int = StationController.defaultToastDurationMs
    ) {
        toastId += 1
        state.toast = Toast(
            id: toastId,
            text: text,
            actionLabel: actionLabel,
            action: action,
            durationMs: durationMs
        )
    }

    private func clearSelection() {
        mapCall("map.clear_selection", nil)
    }

    private func clearRoute() {
        _ = try? mirrored("route.clear", nil)
    }

    /// A session call whose effect the map shows (the route, the traveller's position).
    private func mirrored(_ method: String, _ payload: [String: Any]?) throws -> String {
        let result = try session.call(method, KnzJSON.encode(payload))
        requestRender()
        return result
    }

    /// Best-effort: nil when there is no map or the call failed.
    @discardableResult
    private func mapCall(_ method: String, _ payload: [String: Any]?) -> String? {
        guard let map else { return nil }
        let result = try? map.call(method, KnzJSON.encode(payload))
        requestRender()
        if let raw = result,
           raw.contains("\"azimuth_rad\""),
           let az = (try? KnzJSON.decode(MapViewState.self, raw))?.azimuthRad,
           az.isFinite {
            state.cameraAzimuthRad = Self.wrapAngleRad(az)
        }
        return result
    }
}
