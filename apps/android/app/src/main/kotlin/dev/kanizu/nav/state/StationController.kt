package dev.kanizu.nav.state

import dev.kanizu.nav.core.CategoriesResult
import dev.kanizu.nav.core.CategoryChip
import dev.kanizu.nav.core.Estimate
import dev.kanizu.nav.core.Guidance
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzException
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.MapViewState
import dev.kanizu.nav.core.NavResponse
import dev.kanizu.nav.core.NavState
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.PickResult
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.PickHit
import dev.kanizu.nav.core.PositionResult
import dev.kanizu.nav.core.QuickPick
import dev.kanizu.nav.core.QuickPicksResult
import dev.kanizu.nav.core.RouteFloor
import dev.kanizu.nav.core.RouteFloors
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.RouteProgress
import dev.kanizu.nav.core.RouteWarnings
import dev.kanizu.nav.core.SearchRecovery
import dev.kanizu.nav.core.SearchResult
import dev.kanizu.nav.guidance.AnnouncePriority
import dev.kanizu.nav.guidance.CueDispatcher
import dev.kanizu.nav.guidance.VoicePreference
import dev.kanizu.nav.i18n.Str
import dev.kanizu.nav.sensors.EngineSnapshotSample
import dev.kanizu.nav.sensors.FieldTraceRecording
import dev.kanizu.nav.sensors.SensorCollecting
import dev.kanizu.nav.sensors.TripRecording
import dev.kanizu.nav.sensors.VersionTapUnlocker
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import java.io.File
import java.util.Base64
import kotlin.math.PI
import kotlin.math.abs
import kotlin.math.atan2
import kotlin.math.hypot

/**
 * Three explicit positioning honesty states:
 * - [None]: no position fix; hide walking times, sort by name, ask for start point.
 * - [Ambiguous]: approximate / low confidence / unconfirmed floor or `zone_ambiguous`.
 * - [Locked]: confident, floor-locked position.
 */
enum class PositionStatus {
    None,
    Ambiguous,
    Locked,
    ;

    companion object {
        const val APPROXIMATE_ACCURACY_M = 8.0
        const val LOW_FLOOR_CONFIDENCE = 0.65

        fun of(here: Estimate?): PositionStatus {
            if (here == null) return None
            if (here.zoneAmbiguous || !here.floorLocked || here.accuracyM > APPROXIMATE_ACCURACY_M || here.floorConfidence < LOW_FLOOR_CONFIDENCE) {
                return Ambiguous
            }
            return Locked
        }
    }
}

enum class RouteProfile(val wire: String, val label: L10n) {
    Fastest("fastest", Str.fastest),
    Shortest("shortest", Str.shortest),
    StepFree("step_free", Str.stepFree),
}

/** A coordinate chosen directly on the map, in package-frame metres on a level. */
data class PickedPoint(
    val x: Double,
    val y: Double,
    val levelId: String,
    val floorShortName: String? = null,
    val label: String? = null,
    val savedSpotId: String? = null,
)

/** One end of a route: the traveller's current location, a station POI, or a map-picked point. */
sealed interface RouteEndpoint {
    data object CurrentLocation : RouteEndpoint
    data class Place(val poi: Poi) : RouteEndpoint
    data class Picked(val point: PickedPoint) : RouteEndpoint

    fun label(lang: Lang, floorName: (String?) -> String = { "—" }): String = when (this) {
        CurrentLocation -> Str.here.get(lang)
        is Place -> poi.name.get(lang)
        is Picked -> {
            point.label?.takeIf { it.isNotBlank() } ?: run {
                val floor = point.floorShortName?.takeIf { it.isNotBlank() }
                    ?: floorName(point.levelId).takeIf { it.isNotBlank() && it != "—" }
                if (floor != null) "${Str.pickedPoint.get(lang)} · $floor" else Str.pickedPoint.get(lang)
            }
        }
    }

    fun l10n(floorName: (String?) -> String = { "—" }): L10n = when (this) {
        CurrentLocation -> Str.here
        is Place -> poi.name
        is Picked -> L10n(
            ja = label(Lang.Ja, floorName),
            en = label(Lang.En, floorName),
            zhHant = label(Lang.ZhHant, floorName),
            zhHans = label(Lang.ZhHans, floorName),
            ko = label(Lang.Ko, floorName),
        )
    }

    fun isSamePlaceAs(other: RouteEndpoint): Boolean = when {
        this is CurrentLocation && other is CurrentLocation -> true
        this is Place && other is Place -> poi.poiId == other.poi.poiId
        this is Picked && other is Picked ->
            point.levelId == other.point.levelId && hypot(point.x - other.point.x, point.y - other.point.y) < 0.5
        else -> false
    }
}

enum class RouteEndpointSlot { Origin, Destination }

/** What a shell-drawn map marker stands for; [wire] is its `map.set_markers` class. */
enum class MarkerKind(val wire: String) {
    DesignatedPoint("designated_point"),
    TransitionNext("transition_next"),
    TransitionBack("transition_back"),
    SavedSpot("saved_spot"),
}

/**
 * A marker the shell draws over the map: the core projects it each frame
 * (`KNZ_LABEL_MARKER` records keyed by [id]) and the shell draws [kind] there.
 * [floorName] is the storey a floor-change bubble leads to.
 */
data class MapMarker(
    val id: Int,
    val kind: MarkerKind,
    val levelId: String,
    val eastM: Double,
    val northM: Double,
    val floorName: String? = null,
    val spotId: String? = null,
    val label: String? = null,
)

sealed interface SearchPurpose {
    data object Browse : SearchPurpose
    data class PickEndpoint(val slot: RouteEndpointSlot, val returnTo: Phase.Preview) : SearchPurpose
}

enum class PaidFilter(val wire: String) {
    All("all"),
    Free("free"),
    Paid("paid"),
}

data class ResultFilter(
    val thisFloor: Boolean = false,
    val paid: PaidFilter = PaidFilter.All,
    val accessibleOnly: Boolean = false,
    /** Only places whose sideloaded content carries this service badge. */
    val badge: ContentBadge? = null,
) {
    val isActive: Boolean get() = thisFloor || paid != PaidFilter.All || accessibleOnly || badge != null
}

/** Where the traveller is in the app's flow; each phase owns the bottom sheet. */
sealed interface Phase {
    data object Browse : Phase

    data class Search(
        val query: String,
        val results: List<Poi>,
        val purpose: SearchPurpose = SearchPurpose.Browse,
    ) : Phase

    /** Active category or submitted keyword results shown on the map and in the results sheet. */
    data class Results(
        val title: L10n,
        val categoryId: String? = null,
        val iconId: String? = null,
        val query: String? = null,
        val results: List<Poi> = emptyList(),
        val filter: ResultFilter = ResultFilter(),
        val recovery: SearchRecovery? = null,
    ) : Phase

    /** Device-local saved places for the active station (PR-F11). */
    data object MySpots : Phase

    data class Detail(val poi: Poi) : Phase

    /** A spot tapped on an empty stretch of floor (指定した場所): a pin, with directions to or from it. */
    data class Designated(val point: PickedPoint) : Phase

    /** All profiles planned as previews; [profile]'s is the session's active route, drawn on the map. */
    data class Preview(
        val origin: RouteEndpoint,
        val destination: RouteEndpoint,
        val profile: RouteProfile,
        val preferIndoor: Boolean = false,
        val options: Map<RouteProfile, RoutePlan> = emptyMap(),
        /** The levels the active route is walked on (`map.route_floors`), in order. */
        val floors: List<RouteFloor> = emptyList(),
        /** The leg the 2D plan is paged to; null for the whole route. */
        val leg: Int? = null,
        /** True when an end of the route is the current location and there is no position fix to stand for it. */
        val needsOrigin: Boolean = false,
    ) : Phase {
        val sameEndpoints: Boolean get() = !needsOrigin && origin.isSamePlaceAs(destination)
        val selected: RoutePlan? get() = if (sameEndpoints || needsOrigin) null else options[profile]
    }

    /** Choosing an origin or destination by positioning the map under a fixed centre pin. */
    data class PickOnMap(val slot: RouteEndpointSlot, val returnTo: Preview) : Phase

    data class Navigating(
        val destination: RouteEndpoint,
        val profile: RouteProfile,
        val plan: RoutePlan,
        val walk: DemoWalk,
        val progress: RouteProgress? = null,
        val nav: NavState? = null,
        val preferIndoor: Boolean = false,
        val optionsOpen: Boolean = false,
        /** Heading-up camera on the traveller; false while the whole route is shown or the user moved the map. */
        val following: Boolean = true,
        /** True while the user manually inspects another floor during active nav (`ManualPeek`), locking the viewed floor until Recenter/Locate. */
        val manualPeek: Boolean = false,
        /** The followed camera turns with the walking direction; the Compass keeps following but holds north up. */
        val headingUp: Boolean = true,
        /** Route origin captured at start so 5 s Undo can rebuild the trip cleanly. */
        val origin: RouteEndpoint = RouteEndpoint.CurrentLocation,
        /** Concrete starting coordinates captured at trip start so Demo Walk Undo re-plans the full route rather than from mid-route `here`. */
        val resolvedOrigin: RouteEndpoint = origin,
        /** What the active route cannot vouch for, refreshed while the trip is open (`route.warnings`). */
        val warnings: RouteWarnings = plan.warnings,
        /** The core's `route_revision` that [plan]'s guidance belongs to. */
        val routeRevision: Long? = null,
    ) : Phase {
        val arrived: Boolean get() = nav?.phase?.isArrived == true || walk.arrived
    }
}

data class UiState(
    val lang: Lang = Lang.Ja,
    val station: PackageInfo? = null,
    val pois: List<Poi> = emptyList(),
    /** Data-driven quick-chips with `count > 0` in the active package. */
    val categories: List<CategoryChip> = emptyList(),
    /** Full category list with `count > 0` in the active package. */
    val allCategories: List<CategoryChip> = emptyList(),
    /** True when the active package has paid/free fare zones. */
    val hasZones: Boolean = false,
    val phase: Phase = Phase.Browse,
    /** The traveller's position as the session last reported it. */
    val here: Estimate? = null,
    /** The first exit: where the demo traveller starts, and where a live map first looks. */
    val homePoiId: String? = null,
    val preferIndoor: Boolean = false,
    val autoWalk: Boolean = true,
    /** Opt-in developer toggle: show demo playback scrubber & step controls in the nav HUD (OFF by default). */
    val showDemoControls: Boolean = false,
    val walkSpeed: Float = 1f,
    /** The next map tap moves the traveller instead of selecting. */
    val teleportArmed: Boolean = false,
    val toast: Toast? = null,
    /** The markers the shell draws over the map, as last handed to `map.set_markers`. */
    val markers: List<MapMarker> = emptyList(),
    /** What 3D shows around the active storey: the storey alone (the default) or "All floors". */
    val cutawayMode: CutawayMode = CutawayMode.SingleFloor,
    /** The spread "All floors" was asked for; the map draws it within [FloorRailModel.explodeMax]. */
    val explode: Float = FloorRailModel.DEFAULT_EXPLODE,
    /** Voice guidance preference persisted across sessions. */
    val voicePref: VoicePreference = VoicePreference.AUTO,
    /** Master haptic feedback toggle persisted across sessions. */
    val hapticsEnabled: Boolean = true,
    /** Optional light tick on Prepare cues persisted across sessions. */
    val prepareHaptics: Boolean = false,
    /** Live hardware sensor collection toggle persisted across sessions (default false for deterministic demo walk). */
    val liveSensorsEnabled: Boolean = false,
    /** Opt-in debug `.knztrip` recording toggle persisted across sessions. */
    val tripRecordingEnabled: Boolean = false,
    /** Persisted flag unlocked by 5-tapping App Version in Release builds (visible automatically in Debug). */
    val fieldToolsUnlocked: Boolean = false,
    /** Opt-in Field Trace JSONL recording state (never persisted; always OFF on cold launch). */
    val fieldTraceRecording: Boolean = false,
    /** Monotonic timestamp (`elapsedRealtime`) when active field trace started, for `REC MM:SS.t`. */
    val fieldTraceStartedMonotonicMs: Long? = null,
    /** Count of manual checkpoints marked during the active field trace (0 when stopped). */
    val fieldTraceMarkCount: Int = 0,
    /** Path of the most recently finished field trace `.jsonl` file for re-export from Settings. */
    val lastFieldTracePath: String? = null,
    /** One-shot path queued to open the native Share Sheet when a field trace finishes. */
    val pendingFieldTraceSharePath: String? = null,
    /** True while the Fix Location modal sheet is open. */
    val fixSheetOpen: Boolean = false,
    /** Effort-ordered quick picks (`position.quick_picks`) shown in the Fix Sheet. */
    val quickPicks: List<QuickPick> = emptyList(),
    /** Bumps every time Rust emits `estimate.relocated == true` so the map puck fades in cleanly. */
    val relocatedSeq: Int = 0,
    /** Latest camera azimuth in radians (0 = north-up in 2D, -0.42 in 3D). */
    val cameraAzimuthRad: Double = 0.0,
    /** Action-choice dialog opened when Locate is tapped with no position fix. */
    val noPositionDialogOpen: Boolean = false,
    /** Action-choice dialog for Inside / Outside fare-gate disambiguation. */
    val zoneDialogOpen: Boolean = false,
    /** Confirmation dialog before deliberately dropping the position fix ("Clear location"). */
    val clearPositionConfirmOpen: Boolean = false,
    /** Resolved device-local saved places for the active station (PR-F11). */
    val mySpots: List<ResolvedMySpot> = emptyList(),
    /** Rich place content from the station's sidecar, joined by `poi_id`; empty without one. */
    val placeContent: PlaceContent = PlaceContent(),
    /** Latest turn cue routed to TalkBack via Compose liveRegion when a screen reader is active. */
    val screenReaderCue: ScreenReaderCue? = null,
    /** Authored `3d/connector_views.json` index loaded once with the verified station package. */
    val connectorViews: ConnectorViewsIndex = ConnectorViewsIndex.EMPTY,
) {
    val canUseCurrentLocation: Boolean get() = here != null
    /** Without live sensors the traveller is simulated: the demo walk and its start point move them. */
    val isDemo: Boolean get() = !liveSensorsEnabled
    val positionStatus: PositionStatus get() = PositionStatus.of(here)
}

enum class ToastAction {
    UndoEndNav,
    OpenSettings,
}

data class Toast(
    val id: Int,
    val text: L10n,
    val actionLabel: L10n? = null,
    val action: ToastAction? = null,
    val durationMs: Long = 2200L,
)

/** The warning texts, in the order the UI shows them. */
val RouteWarnings.texts: List<L10n>
    get() = listOfNotNull(Str.routeStaleOverlay.takeIf { staleOverlay }, Str.routeWidthUnverified.takeIf { widthUnverified })

data class ScreenReaderCue(
    val id: Long,
    val text: String,
    val priority: AnnouncePriority,
)

/** Persistence hook for Arena 0 guidance preferences (backed by SharedPreferences in [StationViewModel]). */
interface GuidancePrefsStore {
    fun getVoicePref(): VoicePreference = VoicePreference.AUTO
    fun setVoicePref(pref: VoicePreference) {}
    fun getHapticsEnabled(): Boolean = true
    fun setHapticsEnabled(enabled: Boolean) {}
    fun getPrepareHaptics(): Boolean = false
    fun setPrepareHaptics(enabled: Boolean) {}
    fun getLiveSensorsEnabled(): Boolean = false
    fun setLiveSensorsEnabled(enabled: Boolean) {}
    fun getTripRecordingEnabled(): Boolean = false
    fun setTripRecordingEnabled(enabled: Boolean) {}
    fun getShowDemoControls(): Boolean = false
    fun setShowDemoControls(enabled: Boolean) {}
    fun getFieldToolsUnlocked(): Boolean = false
    fun setFieldToolsUnlocked(unlocked: Boolean) {}
}

/**
 * The app's state machine over one session and one map. Everything it does
 * goes through two [JsonCaller]s, so it runs against fakes in unit tests.
 * Call it from one thread (the UI thread); session calls take well under the
 * 5 ms the core is held to.
 *
 * The map draws nothing new once it settles until asked, so every map call and
 * every session call the map mirrors (the route, the traveller) ends in
 * [requestRender]: see [mapCall] and [mirrored].
 */
class StationController(
    private val session: JsonCaller,
    private val requestRender: () -> Unit = {},
    private val prefs: GuidancePrefsStore = object : GuidancePrefsStore {},
    private val onSpeak: (text: String, lang: String) -> Unit = { _, _ -> },
    private val onCancelSpeech: () -> Unit = {},
    private val onHaptic: (kind: String) -> Unit = {},
    private val isHeadphonesConnected: () -> Boolean = { false },
    private val isScreenReaderActive: () -> Boolean = { false },
    private val onAnnounce: (text: String, lang: String, priority: AnnouncePriority) -> Unit = { _, _, _ -> },
    private val sensorCollector: SensorCollecting? = null,
    private val tripRecorder: TripRecording? = null,
    private val fieldTraceRecorder: FieldTraceRecording? = null,
    private val mySpotsStore: MySpotStore = MySpotStore(InMemoryMySpotPersistence()),
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val _state = MutableStateFlow(
        UiState(
            voicePref = prefs.getVoicePref(),
            hapticsEnabled = prefs.getHapticsEnabled(),
            prepareHaptics = prefs.getPrepareHaptics(),
            liveSensorsEnabled = prefs.getLiveSensorsEnabled(),
            tripRecordingEnabled = prefs.getTripRecordingEnabled(),
            showDemoControls = prefs.getShowDemoControls(),
            fieldToolsUnlocked = prefs.getFieldToolsUnlocked(),
            lastFieldTracePath = fieldTraceRecorder?.lastFinishedPath,
        ),
    )
    val state: StateFlow<UiState> = _state.asStateFlow()

    /** The map of this session, once it exists; calls on it are best-effort (a missing map draws nothing). */
    var map: JsonCaller? = null

    private val cueDispatcher = CueDispatcher()
    private val versionTapUnlocker = VersionTapUnlocker()
    private var sensorsStartedBySelf = false
    private var fieldTraceStartedBySelf = false

    private var clock = 0L
    private var toastId = 0
    private var announceSeq = 0L
    private data class EndedNavSnapshot(
        val phase: Phase.Navigating,
        val walk: DemoWalk,
        val here: Estimate?,
        val progress: RouteProgress?,
        val nav: NavState?,
    )
    private var endedNavSnapshot: EndedNavSnapshot? = null
    private var followedLevel: String? = null
    /** The user moved the map by hand since the previewed route was last framed: a new viewport leaves their view alone. */
    private var previewMoved = false
    /** The map's view mode, as this controller last set it: a new map starts in plan. */
    private var threeD = false
    /** The markers last handed to the map. */
    private var sentMarkers: List<MapMarker> = emptyList()
    /** The result-set POI IDs last handed to `map.set_result_set`. */
    private var sentResultSet: List<String> = emptyList()
    /** One-level back stack: the result set a [Phase.Detail] sheet was opened from. */
    private var returnToResults: Phase.Results? = null
    /** One-level back stack: true when [Phase.Detail] or [Phase.Designated] was opened from [Phase.MySpots]. */
    private var returnToMySpots = false
    /**
     * High-frequency Demo Walk state kept outside [_state] so 60 Hz frame ticks drive
     * `position.scrub` + `map.fly_to` smoothly without triggering 120 Hz Compose recompositions.
     * [_state] is published atomically at ~5 Hz or immediately on step/banner/floor/phase changes.
     */
    private var liveWalk: DemoWalk? = null
    private var liveHere: Estimate? = null
    private var liveProgress: RouteProgress? = null
    private var liveNav: NavState? = null
    private var hudPublishAccumS = 0.0
    private var navTickAccumS = 0.0
    /**
     * The position fix was made up by the demo (the start point, or the walk along the route),
     * not given by the traveller or the sensors: live mode must not take it as where they are.
     */
    private var hereIsSynthetic = false
    /**
     * The blue dot [load] opened the map on, until it is shown: the first viewport frames the whole station over it,
     * so it is shown again once the map has attached ([onMapAttached]) and the sheet has settled for this station
     * ([onLayoutSettled]). Dropped by any camera move before then.
     */
    private var openingView: Estimate? = null
    private var mapAttached = false
    private var laidOut = false

    /** Timestamps for positioning inputs: the wall clock, but never going backwards. */
    private fun timestamp(): Long = maxOf(now(), clock + 1).also { clock = it }

    // ── Place content (sidecar) ──────────────────────────────────────────

    /**
     * Loads the sidecar at [path] beside the open package (`content.load_sidecar`); a bad one
     * leaves whatever was loaded before. With [announce], a toast says how it went.
     */
    fun loadSidecar(path: String, announce: Boolean = true): Boolean {
        val lang = state.value.lang
        val payload = buildJsonObject {
            put("path", path)
            put("lang", lang.code)
        }
        val summary = runCatching { decode<ContentSummary>(session.call("content.load_sidecar", payload.toString())) }.getOrNull()
        if (summary == null) {
            if (announce) toast(PlaceContentStrings.failed)
            return false
        }
        _state.update { it.copy(placeContent = PlaceContent.of(summary)) }
        refreshResults()
        if (announce) toast(PlaceContentStrings.loaded(summary.matched))
        return true
    }

    /** Says a sidecar could not be read before it reached the core (a file the picker could not copy). */
    fun loadSidecarFailed() = toast(PlaceContentStrings.failed)

    /** Drops the sidecar: every place goes back to what the package says of it. */
    fun clearSidecar() {
        runCatching { session.call("content.clear_sidecar", "") }
        _state.update { it.copy(placeContent = PlaceContent()) }
        refreshResults()
    }

    /** The hero photo of [poiId] as stored in the sidecar (encoded), or null when it has none. */
    fun contentImage(poiId: String): ByteArray? {
        if (state.value.placeContent[poiId]?.heroImage == null) return null
        val payload = buildJsonObject { put("poi_id", poiId) }
        return runCatching {
            val image = decode<ContentImageResult>(session.call("content.image", payload.toString())).image ?: return null
            Base64.getDecoder().decode(image.base64)
        }.getOrNull()
    }

    private fun contentSummary(lang: Lang): ContentSummary? {
        val payload = buildJsonObject { put("lang", lang.code) }
        return runCatching { decode<ContentSummary>(session.call("content.summary", payload.toString())) }.getOrNull()
    }

    /** A badge filter on a result set means nothing once its sidecar is gone or swapped: queried again. */
    private fun refreshResults() {
        val results = state.value.phase as? Phase.Results ?: return
        val badge = results.filter.badge
        val filter = if (badge != null && badge !in state.value.placeContent.badges) results.filter.copy(badge = null) else results.filter
        setResultFilter(filter, activeLevelId = null)
    }

    @Serializable
    private class ContentImage(val base64: String)

    @Serializable
    private class ContentImageResult(val image: ContentImage? = null)

    // ── Loading ──────────────────────────────────────────────────────────

    fun load(
        info: PackageInfo,
        pois: List<Poi>,
        lang: Lang,
        connectorViews: ConnectorViewsIndex = ConnectorViewsIndex.EMPTY,
    ) {
        stopFieldTrace(triggerShare = false)
        stopLiveSensorsAndRecording()
        resetGuidance()
        val visible = pois.filter { !it.hidden }
        val home = visible.firstOrNull { it.category == "exit" } ?: visible.firstOrNull()
        val summary = runCatching { decode<CategoriesResult>(session.call("search.categories", "")) }.getOrNull()
        val resolvedSpots = mySpotsStore.resolveAll(info, visible)
        _state.value = UiState(
            lang = lang,
            station = info,
            pois = visible,
            categories = summary?.chips?.filter { it.count > 0 }.orEmpty(),
            allCategories = summary?.categories?.filter { it.count > 0 }.orEmpty(),
            hasZones = summary?.hasZones ?: false,
            homePoiId = home?.poiId,
            preferIndoor = state.value.preferIndoor,
            autoWalk = state.value.autoWalk,
            showDemoControls = state.value.showDemoControls,
            walkSpeed = state.value.walkSpeed,
            cutawayMode = state.value.cutawayMode,
            explode = state.value.explode,
            voicePref = state.value.voicePref,
            hapticsEnabled = state.value.hapticsEnabled,
            prepareHaptics = state.value.prepareHaptics,
            liveSensorsEnabled = state.value.liveSensorsEnabled,
            tripRecordingEnabled = state.value.tripRecordingEnabled,
            fieldToolsUnlocked = state.value.fieldToolsUnlocked,
            lastFieldTracePath = state.value.lastFieldTracePath ?: fieldTraceRecorder?.lastFinishedPath,
            mySpots = resolvedSpots,
            connectorViews = connectorViews,
        )
        // A new map opens on a single floor at the default spread: carry the user's choice over.
        if (state.value.cutawayMode != CutawayMode.SingleFloor) mapCall("map.set_cutaway_mode", buildJsonObject { put("mode", state.value.cutawayMode.wire) })
        if (state.value.explode != FloorRailModel.DEFAULT_EXPLODE) mapCall("map.set_explode", buildJsonObject { put("factor", state.value.explode) })
        threeD = false
        sentMarkers = emptyList()
        sentResultSet = emptyList()
        returnToResults = null
        returnToMySpots = false
        endedNavSnapshot = null
        hereIsSynthetic = false
        openingView = null
        if (home != null) {
            // Use the same close view as Locate, centred on the actual pin.
            if (state.value.isDemo && seedDemoPosition(home.poiId)) {
                locate()
                openingView = (liveHere ?: state.value.here)?.takeIf { it.xyz.size >= 2 }
            } else {
                frameCamera(home)
            }
        }
        syncMarkers()
        pendingAnchorUrl?.let { pending ->
            pendingAnchorUrl = null
            scanAnchor(pending)
        }
    }

    private var pendingAnchorUrl: String? = null

    fun setLang(lang: Lang) {
        _state.update { it.copy(lang = lang) }
        // Sidecar text is resolved per language by the core: the same records, read again.
        if (state.value.placeContent.loaded) contentSummary(lang)?.let { summary -> _state.update { it.copy(placeContent = it.placeContent.copy(records = PlaceContent.of(summary).records)) } }
        val navPhase = state.value.phase as? Phase.Navigating ?: return
        val res = navCall("nav.set_options", buildJsonObject {
            put("locale", lang.code)
            put("now_ms", timestamp())
        })
        res?.nav?.let { nextNav ->
            liveNav = nextNav
            _state.update { s ->
                val cur = s.phase as? Phase.Navigating ?: return@update s
                s.copy(phase = cur.copy(nav = nextNav))
            }
            dispatchCues(nextNav)
        }
    }

    fun setVoicePref(pref: VoicePreference) {
        prefs.setVoicePref(pref)
        _state.update { it.copy(voicePref = pref) }
        if (pref == VoicePreference.OFF) {
            onCancelSpeech()
        }
        if (state.value.phase !is Phase.Navigating) return
        val res = navCall("nav.set_options", buildJsonObject {
            put("voice", effectiveVoiceMode())
            put("now_ms", timestamp())
        })
        res?.nav?.let { nextNav ->
            liveNav = nextNav
            _state.update { s ->
                val cur = s.phase as? Phase.Navigating ?: return@update s
                s.copy(phase = cur.copy(nav = nextNav))
            }
            dispatchCues(nextNav)
        }
    }

    fun setHapticsEnabled(enabled: Boolean) {
        prefs.setHapticsEnabled(enabled)
        _state.update { it.copy(hapticsEnabled = enabled) }
    }

    fun setPrepareHaptics(enabled: Boolean) {
        prefs.setPrepareHaptics(enabled)
        _state.update { it.copy(prepareHaptics = enabled) }
    }

    /** Plays a sample directional haptic pattern from Settings so riders can learn left vs right. */
    fun previewHaptic(kind: String) {
        if (!state.value.hapticsEnabled) return
        onHaptic(kind)
    }

    fun setLiveSensorsEnabled(enabled: Boolean) {
        prefs.setLiveSensorsEnabled(enabled)
        if (enabled) {
            _state.update { it.copy(liveSensorsEnabled = true) }
            val nav = state.value.phase as? Phase.Navigating
            if (hereIsSynthetic) {
                forgetPosition()
                if (nav != null) restartTripWithoutDemoPosition(nav)
            } else if (nav != null && (liveWalk ?: nav.walk).playing) {
                val pausedWalk = (liveWalk ?: nav.walk).copy(playing = false)
                liveWalk = pausedWalk
                _state.update { s ->
                    val cur = s.phase as? Phase.Navigating ?: return@update s
                    s.copy(phase = cur.copy(walk = pausedWalk))
                }
            }
        } else {
            _state.update { it.copy(liveSensorsEnabled = false) }
        }
        syncSensorsForNavigation()
    }

    /**
     * Live mode took over a trip the demo was walking: the trip's progress and confidence came from
     * made-up fixes, so it starts again from nothing and waits for the sensors or the traveller's own fix.
     */
    private fun restartTripWithoutDemoPosition(nav: Phase.Navigating) {
        if (nav.plan.guidance == null) {
            // The core withdrew the route (blocked): there is nothing to start, and the block was
            // measured from the demo's made-up position. The preview plans again from a live fix.
            val stepFree = (liveNav ?: nav.nav)?.prompt?.kind == "step_free_blocked"
            closeTripToPreview(NavResponse(outcome = if (stepFree) "step_free_blocked_by_outage" else "no_route"), nav)
            if (!stepFree) toast(Str.noRouteGeneric)
            return
        }
        resetGuidance()
        val walk = (liveWalk ?: nav.walk).copy(progressM = 0.0, playing = false)
        liveWalk = walk
        liveProgress = null
        hudPublishAccumS = 0.0
        navTickAccumS = 0.0
        val s = state.value
        val started = navCall("nav.start", buildJsonObject {
            put("mode", "live")
            put("locale", s.lang.code)
            put("voice", effectiveVoiceMode())
            put("profile", nav.profile.wire)
            put("prefer_indoor", nav.preferIndoor)
            put("demo_speed", s.walkSpeed.toDouble())
            put("now_ms", timestamp())
        })
        if (started == null || started.refused) {
            closeTripToPreview(started, nav)
            return
        }
        liveNav = started.nav
        _state.update { st ->
            val cur = st.phase as? Phase.Navigating ?: return@update st
            st.copy(phase = cur.copy(walk = walk, progress = null, nav = liveNav))
        }
        val replanned = started.guidance
        if (replanned != null) {
            adoptGuidance(replanned, started.routeRevision, progressM = 0.0)
        } else {
            syncRouteRevision(started.routeRevision, guidance = null, progressM = 0.0)
        }
        refreshRouteWarnings(announceAdded = true)
        dispatchCues(liveNav)
    }

    /**
     * `nav.start` on a trip already open (live mode took over, or a replay) started nothing: the
     * core found no route left under the trip's constraints, or could not start one. The trip
     * closes and its preview shows why, as [startNav] does for a stale preview.
     */
    private fun closeTripToPreview(started: NavResponse?, trip: Phase.Navigating) {
        teardownNavigation(liveHere ?: state.value.here)
        refuseStaleStart(started, Phase.Preview(trip.origin, trip.destination, trip.profile, trip.preferIndoor))
    }

    /** Handles runtime location/activity permission grant or denial when turning Live Sensors ON. */
    fun onSensorPermissionResult(granted: Boolean) {
        if (granted) {
            setLiveSensorsEnabled(true)
        } else {
            setLiveSensorsEnabled(false)
            toast(
                text = Str.sensorPermissionDenied,
                actionLabel = Str.openSettings,
                action = ToastAction.OpenSettings,
                durationMs = UNDO_TOAST_DURATION_MS,
            )
        }
    }

    fun setShowDemoControls(enabled: Boolean) {
        prefs.setShowDemoControls(enabled)
        _state.update { it.copy(showDemoControls = enabled) }
    }

    fun setTripRecordingEnabled(enabled: Boolean) {
        prefs.setTripRecordingEnabled(enabled)
        _state.update { it.copy(tripRecordingEnabled = enabled) }
        syncSensorsForNavigation()
    }

    /** Registers a tap on the App Version row; 5 taps within 3 seconds unlocks Field Diagnostics. */
    fun onAppVersionTap(nowMs: Long = now()): Boolean {
        if (state.value.fieldToolsUnlocked) return false
        if (!versionTapUnlocker.registerTap(nowMs)) return false
        unlockFieldTools()
        return true
    }

    fun unlockFieldTools() {
        prefs.setFieldToolsUnlocked(true)
        _state.update { it.copy(fieldToolsUnlocked = true) }
        if (state.value.hapticsEnabled) {
            onHaptic("tick")
        }
        toast(Str.fieldToolsUnlockedToast)
    }

    /** Starts or stops opt-in Field Trace JSONL recording; stopping triggers share when [triggerShareOnStop] is true. */
    fun setFieldTraceRecording(enabled: Boolean, triggerShareOnStop: Boolean = true): File? {
        if (!enabled) {
            return stopFieldTrace(triggerShare = triggerShareOnStop)
        }
        if (state.value.fieldTraceRecording) return null
        val recorder = fieldTraceRecorder ?: return null
        val s = state.value
        val nav = s.phase as? Phase.Navigating
        val demoPlaying = (liveWalk ?: nav?.walk)?.playing == true
        if (s.liveSensorsEnabled && !demoPlaying && sensorCollector != null && !sensorCollector.isActive) {
            sensorCollector.start()
            sensorsStartedBySelf = true
        }
        val liveActive = sensorCollector?.isActive == true
        val stationId = s.station?.stationId?.takeIf { it.isNotBlank() } ?: "station"
        val gen = (s.station?.generation ?: 0L).toInt()
        val startedMono = recorder.start(
            stationId = stationId,
            packageGeneration = gen,
            liveSensorsActive = liveActive,
        ) ?: return null
        fieldTraceStartedBySelf = true
        sensorCollector?.setTraceSink(recorder)
        _state.update {
            it.copy(
                fieldTraceRecording = true,
                fieldTraceStartedMonotonicMs = startedMono,
                fieldTraceMarkCount = 0,
                pendingFieldTraceSharePath = null,
            )
        }
        maybeRecordEngineSnapshot(force = true)
        return null
    }

    fun stopFieldTrace(triggerShare: Boolean = false): File? {
        val active = state.value.fieldTraceRecording || fieldTraceStartedBySelf
        if (!active) return null
        val wasSelf = fieldTraceStartedBySelf
        fieldTraceStartedBySelf = false
        if (wasSelf) {
            sensorCollector?.setTraceSink(null)
        }
        val file = if (wasSelf) fieldTraceRecorder?.stop() else null
        _state.update { s ->
            s.copy(
                fieldTraceRecording = false,
                fieldTraceStartedMonotonicMs = null,
                fieldTraceMarkCount = 0,
                lastFieldTracePath = file?.absolutePath ?: s.lastFieldTracePath,
                pendingFieldTraceSharePath = if (triggerShare && file != null) file.absolutePath else s.pendingFieldTraceSharePath,
            )
        }
        syncSensorsForNavigation()
        return file
    }

    /** Records a numbered manual checkpoint (`mark`) at the current estimated position, with optional ground truth. */
    fun recordFieldTraceMark(
        label: String? = null,
        gtLabel: String? = null,
        gtNodeId: Int? = null,
        gtFloorId: String? = null,
        gtXM: Double? = null,
        gtYM: Double? = null,
    ): Int? {
        if (!state.value.fieldTraceRecording) return null
        val here = liveHere ?: state.value.here
        val seq = fieldTraceRecorder?.recordMark(
            label = label,
            floorId = here?.levelId,
            xM = here?.xyz?.getOrNull(0),
            yM = here?.xyz?.getOrNull(1),
            gtLabel = gtLabel,
            gtNodeId = gtNodeId,
            gtFloorId = gtFloorId,
            gtXM = gtXM,
            gtYM = gtYM,
        ) ?: return null
        _state.update { it.copy(fieldTraceMarkCount = seq) }
        if (state.value.hapticsEnabled) {
            onHaptic("tick")
        }
        maybeRecordEngineSnapshot(force = true)
        return seq
    }

    /** Periodic (~2 Hz) engine snapshot heartbeat called while the HUD recording pill is visible. */
    fun pollFieldTraceSnapshot() {
        maybeRecordEngineSnapshot(force = false)
    }

    fun consumeFieldTraceShare() {
        _state.update { if (it.pendingFieldTraceSharePath != null) it.copy(pendingFieldTraceSharePath = null) else it }
    }

    /** Refreshes `lastFieldTracePath` from the shared recorder after a previous controller flushes on station switch. */
    fun syncLastFieldTracePath() {
        val path = fieldTraceRecorder?.lastFinishedPath ?: return
        if (state.value.lastFieldTracePath != path) {
            _state.update { it.copy(lastFieldTracePath = path) }
        }
    }

    private fun maybeRecordEngineSnapshot(force: Boolean) {
        if (!state.value.fieldTraceRecording) return
        val recorder = fieldTraceRecorder ?: return
        val s = state.value
        val here = liveHere ?: s.here
        val navPhase = s.phase as? Phase.Navigating
        val phaseWire = when (s.phase) {
            Phase.Browse -> "explore"
            is Phase.Search -> "search"
            is Phase.Results -> "results"
            Phase.MySpots -> "my_spots"
            is Phase.Detail -> "detail"
            is Phase.Designated -> "designated"
            is Phase.Preview -> "preview"
            is Phase.PickOnMap -> "pick_on_map"
            is Phase.Navigating -> "navigating"
        }
        val activeStepIdx = liveNav?.stepIndex
            ?: navPhase?.nav?.stepIndex
            ?: liveProgress?.stepIndex
            ?: navPhase?.progress?.stepIndex
        val remainingM = liveNav?.hud?.remainingM
            ?: navPhase?.nav?.hud?.remainingM
            ?: liveProgress?.remainingM
            ?: navPhase?.progress?.remainingM
        val routeProfile = navPhase?.profile?.wire ?: (s.phase as? Phase.Preview)?.profile?.wire
        recorder.recordEngineSnapshot(
            EngineSnapshotSample(
                phase = phaseWire,
                floorId = here?.levelId,
                xM = here?.xyz?.getOrNull(0),
                yM = here?.xyz?.getOrNull(1),
                headingDeg = here?.headingDeg,
                confidence = here?.floorConfidence,
                uncertaintyM = here?.accuracyM,
                stale = here == null || PositionStatus.of(here) != PositionStatus.Locked,
                activeStepIdx = activeStepIdx,
                remainingM = remainingM,
                routeProfile = routeProfile,
                tier = here?.tier?.takeIf { it.isNotBlank() },
                nodeId = here?.nodeId,
                edgeId = here?.edgeId,
                floorLocked = here?.floorLocked,
                zoneAmbiguous = here?.zoneAmbiguous,
                hypotheses = here?.hypotheses,
                verticalMode = here?.vertical?.mode?.takeIf { it.isNotBlank() },
                baroQuarantined = here?.baro?.quarantined,
                pistonSpikeRejected = here?.baro?.pistonSpikeRejected,
                spikesRejectedTotal = here?.baro?.spikesRejectedTotal,
                baroAltitudeM = here?.baro?.altitudeM,
                baroFilteredHpa = here?.baro?.filteredHpa,
                radioVerdict = here?.radio?.verdict?.takeIf { it.isNotBlank() },
            ),
            force = force,
        )
    }

    private fun recordFieldTraceUserFix(kind: String, payload: JsonObject) {
        if (state.value.fieldTraceRecording) {
            fieldTraceRecorder?.recordUserFix(kind, payload)
        }
    }

    fun shutdownSensors() {
        stopFieldTrace(triggerShare = false)
        sensorsStartedBySelf = true
        stopLiveSensorsAndRecording()
    }

    fun shouldAcceptLiveSensors(): Boolean {
        val s = state.value
        val nav = s.phase as? Phase.Navigating
        val demoPlaying = (liveWalk ?: nav?.walk)?.playing == true
        return s.liveSensorsEnabled && !demoPlaying && (nav != null || s.fieldTraceRecording)
    }

    fun recordLiveSensorBatch(payload: JsonObject) {
        if (state.value.phase is Phase.Navigating && state.value.tripRecordingEnabled) {
            tripRecorder?.recordSensors(payload)
        }
    }

    fun applyLiveSensorResponse(rawJson: String) {
        if (!shouldAcceptLiveSensors()) return
        val result = runCatching { decode<PositionResult>(rawJson) }.getOrNull() ?: return
        requestRender()
        applyPositionResult(result, forcePublish = true)
    }

    /** Synchronous helper for unit tests driving live sensor batches directly. */
    fun onLiveSensorBatch(payload: JsonObject) {
        if (!shouldAcceptLiveSensors()) return
        recordLiveSensorBatch(payload)
        val raw = runCatching { mirrored("position.sensors", payload) }.getOrNull() ?: return
        applyLiveSensorResponse(raw)
    }

    private fun syncSensorsForNavigation() {
        val s = state.value
        val nav = s.phase as? Phase.Navigating
        val demoPlaying = (liveWalk ?: nav?.walk)?.playing == true
        val shouldRunSensors = s.liveSensorsEnabled && !demoPlaying && (nav != null || s.fieldTraceRecording)
        val shouldRunTrip = nav != null && s.liveSensorsEnabled && !demoPlaying && s.tripRecordingEnabled
        if (shouldRunSensors) {
            if (sensorCollector != null && !sensorCollector.isActive) {
                sensorCollector.start()
                sensorsStartedBySelf = true
            }
            if (s.fieldTraceRecording && fieldTraceRecorder != null) {
                sensorCollector?.setTraceSink(fieldTraceRecorder)
            }
            if (shouldRunTrip && tripRecorder != null && !tripRecorder.isRecording) {
                val stationId = s.station?.stationId ?: "unknown"
                val gen = (s.station?.generation ?: 0L).toInt()
                tripRecorder.start(stationId, gen)
                sensorsStartedBySelf = true
            } else if (!shouldRunTrip && tripRecorder?.isRecording == true) {
                tripRecorder.stop()
            }
        } else {
            stopLiveSensorsAndRecording()
        }
    }

    private fun stopLiveSensorsAndRecording() {
        if (!sensorsStartedBySelf) return
        if (sensorCollector?.isActive == true) {
            sensorCollector.stop()
        }
        if (tripRecorder?.isRecording == true) {
            tripRecorder.stop()
        }
        sensorsStartedBySelf = false
    }

    // ── Browse, search, detail ───────────────────────────────────────────

    /** Leaving a route preview for search drops the previewed route, as the web app does, and the preview's 3D overview with it. */
    fun openSearch() {
        if (state.value.phase is Phase.Preview) {
            clearRoute()
            showStationPlan()
        }
        if (state.value.phase is Phase.Detail) clearSelection()
        returnToResults = null
        returnToMySpots = false
        val s = state.value
        _state.update { it.copy(phase = Phase.Search("", s.pois.sortedBy { p -> p.name.get(s.lang) }, SearchPurpose.Browse)) }
        syncMarkers()
        syncResultSet()
    }

    /** Opens a station category / quick-chip in result-set mode, pinning matching places on the map. */
    fun openCategory(chip: CategoryChip) {
        if (state.value.phase is Phase.Preview) {
            clearRoute()
            showStationPlan()
        }
        if (state.value.phase is Phase.Detail) clearSelection()
        returnToResults = null
        returnToMySpots = false
        val filter = ResultFilter()
        val found = queryResults(categoryId = chip.id, query = null, filter = filter, activeLevelId = null)
        _state.update {
            it.copy(
                phase = Phase.Results(
                    title = chip.label,
                    categoryId = chip.id,
                    iconId = chip.iconId,
                    query = null,
                    results = found.hits,
                    filter = filter,
                    recovery = found.recovery,
                ),
            )
        }
        syncMarkers()
        syncResultSet()
    }

    /** Submits the current browse search text into result-set mode so matching places appear as pins on the map. */
    fun submitSearch() {
        val current = state.value.phase as? Phase.Search ?: return
        if (current.purpose !is SearchPurpose.Browse || current.query.isBlank()) return
        returnToResults = null
        returnToMySpots = false
        val filter = ResultFilter()
        val found = queryResults(categoryId = null, query = current.query, filter = filter, activeLevelId = null)
        _state.update {
            it.copy(
                phase = Phase.Results(
                    title = L10n(current.query, current.query),
                    categoryId = null,
                    iconId = null,
                    query = current.query,
                    results = found.hits,
                    filter = filter,
                    recovery = found.recovery,
                ),
            )
        }
        syncMarkers()
        syncResultSet()
    }

    /** Updates filters on the active result set, re-querying the core and refreshing map result pins. */
    fun setResultFilter(filter: ResultFilter, activeLevelId: String? = null) {
        val s = state.value
        val current = s.phase as? Phase.Results ?: return
        val effective = if (s.hasZones) filter else filter.copy(paid = PaidFilter.All)
        val levelId = if (effective.thisFloor) activeLevelId ?: s.here?.levelId else null
        val found = queryResults(
            categoryId = current.categoryId,
            query = current.query,
            filter = effective,
            activeLevelId = levelId,
        )
        _state.update { it.copy(phase = current.copy(results = found.hits, filter = effective, recovery = found.recovery)) }
        syncResultSet()
    }

    /**
     * Ranks by walking time from where the traveller is (fastest, with the indoor preference, so a
     * row's minutes match the route preview); omitted when the app does not know where that is.
     */
    private fun JsonObjectBuilder.walkingRank(s: UiState) {
        val from = endpointJson(RouteEndpoint.CurrentLocation, s) ?: return
        putJsonObject("rank_by_walking") {
            put("from", from)
            put("profile", RouteProfile.Fastest.wire)
            put("prefer_indoor", s.preferIndoor)
        }
    }

    private class Found(val hits: List<Poi>, val recovery: SearchRecovery?)

    private fun queryResults(
        categoryId: String?,
        query: String?,
        filter: ResultFilter,
        activeLevelId: String?,
    ): Found {
        val s = state.value
        val payload = buildJsonObject {
            put("lang", s.lang.bcp47)
            // The badge filter runs on the hits, so it must see every match, not the first 200.
            put("limit", if (filter.badge != null) PlaceContent.BADGE_SEARCH_LIMIT else 200)
            walkingRank(s)
            categoryId?.let { put("category", it) }
            query?.takeIf { it.isNotBlank() }?.let { put("text", it) }
            activeLevelId?.takeIf { it.isNotBlank() }?.let { put("level_id", it) }
            if (s.hasZones && filter.paid != PaidFilter.All) put("paid", filter.paid.wire)
            if (filter.accessibleOnly) put("accessible_only", true)
        }
        val found = runCatching { decode<SearchResult>(session.call("search.query", payload.toString())) }.getOrNull()
        val badge = filter.badge
        val rawHits = found?.hits?.filter { !it.hidden && (badge == null || s.placeContent.has(it.poiId, badge)) }.orEmpty()
        val hits = if (s.canUseCurrentLocation) {
            rawHits
        } else {
            rawHits
                .map { it.copy(walkS = null, walkM = null) }
                .sortedBy { it.name.get(s.lang) }
        }
        return Found(hits, found?.recovery)
    }

    /** Opens search to replace the origin or destination of the active route preview without dropping it. */
    fun editEndpoint(slot: RouteEndpointSlot) {
        val preview = state.value.phase as? Phase.Preview ?: return
        val s = state.value
        _state.update {
            it.copy(
                phase = Phase.Search(
                    query = "",
                    results = s.pois.sortedBy { p -> p.name.get(s.lang) },
                    purpose = SearchPurpose.PickEndpoint(slot, preview),
                ),
            )
        }
        syncMarkers()
    }

    fun setQuery(query: String) {
        val s = state.value
        val current = s.phase as? Phase.Search ?: return
        val results = if (query.isBlank()) {
            s.pois.sortedBy { it.name.get(s.lang) }
        } else {
            val payload = buildJsonObject {
                put("text", query)
                put("lang", s.lang.bcp47)
                put("limit", 40)
                walkingRank(s)
            }
            val raw = runCatching { decode<SearchResult>(session.call("search.query", payload.toString())).hits.filter { !it.hidden } }.getOrDefault(emptyList())
            if (s.canUseCurrentLocation) raw else raw.map { it.copy(walkS = null, walkM = null) }.sortedBy { it.name.get(s.lang) }
        }
        _state.update { it.copy(phase = Phase.Search(query, results, current.purpose)) }
    }

    fun selectPoi(poiId: String) {
        val s = state.value
        val poi = s.pois.firstOrNull { it.poiId == poiId } ?: return
        val pickPurpose = (s.phase as? Phase.Search)?.purpose as? SearchPurpose.PickEndpoint
        if (pickPurpose != null) {
            applyEndpoint(pickPurpose.returnTo, pickPurpose.slot, RouteEndpoint.Place(poi))
            return
        }
        when (s.phase) {
            is Phase.Results -> {
                returnToResults = s.phase
                returnToMySpots = false
            }
            Phase.MySpots -> {
                returnToResults = null
                returnToMySpots = true
            }
            is Phase.Detail, is Phase.Designated -> Unit
            else -> {
                returnToResults = null
                returnToMySpots = false
            }
        }
        mapCall("map.focus_poi", buildJsonObject {
            put("poi_id", poiId)
            put("select", true)
        })
        _state.update { it.copy(phase = Phase.Detail(poi)) }
        syncMarkers()
        syncResultSet()
    }

    /** Tapping a result pin on the map opens that POI's detail sheet while keeping the result set active. */
    fun onResultPinTap(labelId: Int, catalog: List<LabelInfo>) {
        val poiId = catalog.getOrNull(labelId)?.poiId ?: return
        selectPoi(poiId)
    }

    /** Fills the endpoint being edited with the traveller's current location (swapping cleanly if already on the other end). */
    fun selectCurrentLocationForEndpoint() {
        val s = state.value
        val purpose = (s.phase as? Phase.Search)?.purpose as? SearchPurpose.PickEndpoint ?: return
        if (!s.canUseCurrentLocation) return
        val preview = purpose.returnTo
        val next = when {
            purpose.slot == RouteEndpointSlot.Origin &&
                preview.destination is RouteEndpoint.CurrentLocation &&
                preview.origin !is RouteEndpoint.CurrentLocation ->
                preview.copy(origin = RouteEndpoint.CurrentLocation, destination = preview.origin)
            purpose.slot == RouteEndpointSlot.Destination &&
                preview.origin is RouteEndpoint.CurrentLocation &&
                preview.destination !is RouteEndpoint.CurrentLocation ->
                preview.copy(origin = preview.destination, destination = RouteEndpoint.CurrentLocation)
            purpose.slot == RouteEndpointSlot.Origin ->
                preview.copy(origin = RouteEndpoint.CurrentLocation)
            else ->
                preview.copy(destination = RouteEndpoint.CurrentLocation)
        }
        replanPreview(next)
    }

    /** Enters map-pick mode for the endpoint currently being chosen. */
    fun beginMapPick() {
        val purpose = (state.value.phase as? Phase.Search)?.purpose as? SearchPurpose.PickEndpoint ?: return
        _state.update { it.copy(phase = Phase.PickOnMap(purpose.slot, purpose.returnTo)) }
    }

    /** Resolves the fixed centre-pin coordinate in points via `map.pick` and applies it to the edited endpoint. */
    fun confirmMapPick(xPt: Float, yPt: Float) {
        val s = state.value
        val pickPhase = s.phase as? Phase.PickOnMap ?: return
        val pick = mapCall("map.pick", buildJsonObject {
            put("x_pt", xPt)
            put("y_pt", yPt)
            put("select", false)
        })?.let { runCatching { decode<PickResult>(it) }.getOrNull() }
        val hit = pick?.hit
        if (hit == null) {
            toast(Str.pickOffMapToast)
            return
        }
        val endpoint: RouteEndpoint? = hit.poiId?.let { id -> s.pois.firstOrNull { it.poiId == id } }?.let { RouteEndpoint.Place(it) }
            ?: pickedPoint(hit, s)?.let { RouteEndpoint.Picked(it) }
        if (endpoint == null) {
            toast(Str.pickOffMapToast)
            return
        }
        applyEndpoint(pickPhase.returnTo, pickPhase.slot, endpoint)
    }

    /** The floor spot a pick hit, with its level and storey name; null without a position or a level. */
    private fun pickedPoint(hit: PickHit, s: UiState): PickedPoint? {
        if (hit.enu.size < 2) return null
        val levelId = hit.levelId ?: s.station?.floors?.getOrNull(hit.floor)?.canonicalLevelId ?: return null
        val levelInfo = s.station?.levels?.firstOrNull { it.levelId == levelId }
        val floorInfo = s.station?.floors?.getOrNull(hit.floor)
        val floorShort = levelInfo?.shortName?.takeIf { it.isNotBlank() }
            ?: floorInfo?.shortName?.takeIf { it.isNotBlank() }
        val existing = s.station?.stationId?.let { sid -> mySpotsStore.findByPoint(sid, levelId, hit.enu[0], hit.enu[1]) }
        return PickedPoint(
            x = hit.enu[0],
            y = hit.enu[1],
            levelId = levelId,
            floorShortName = floorShort,
            label = existing?.name,
            savedSpotId = existing?.id,
        )
    }

    /**
     * A tap on the map, in points. A place's label or room opens the place; an empty stretch of
     * floor drops a pin there and opens the selected point (指定した場所); off the station, nothing.
     */
    fun onMapTap(xPt: Float, yPt: Float) {
        val s = state.value
        if (s.phase is Phase.Preview || s.phase is Phase.PickOnMap ||
            (s.phase as? Phase.Search)?.purpose is SearchPurpose.PickEndpoint ||
            (s.phase is Phase.Navigating && !s.teleportArmed)
        ) return
        val pick = mapCall("map.pick", buildJsonObject {
            put("x_pt", xPt)
            put("y_pt", yPt)
            put("select", !s.teleportArmed)
        })?.let { runCatching { decode<PickResult>(it) }.getOrNull() } ?: return
        val hit = pick.hit
        if (s.teleportArmed) {
            if (hit == null) return
            val at = if (hit.poiId != null) {
                buildJsonObject { put("poi_id", hit.poiId) }
            } else {
                buildJsonObject {
                    put("x", hit.enu.getOrElse(0) { 0.0 })
                    put("y", hit.enu.getOrElse(1) { 0.0 })
                    hit.levelId?.let { put("level_id", it) }
                }
            }
            if (pinAt(at)) {
                _state.update { it.copy(teleportArmed = false) }
                toast(Str.teleportedToast)
            }
            return
        }
        val poi = hit?.poiId?.let { id -> s.pois.firstOrNull { it.poiId == id } }
        val spot = if (poi == null && hit != null) pickedPoint(hit, s) else null
        val nextPhase: Phase = when {
            poi != null -> {
                when (s.phase) {
                    is Phase.Results -> {
                        returnToResults = s.phase
                        returnToMySpots = false
                    }
                    Phase.MySpots -> {
                        returnToResults = null
                        returnToMySpots = true
                    }
                    is Phase.Detail, is Phase.Designated -> Unit
                    else -> {
                        returnToResults = null
                        returnToMySpots = false
                    }
                }
                Phase.Detail(poi)
            }
            spot != null -> {
                // A bare spot is no room: the unit the pick highlighted under it is not what was chosen.
                returnToResults = null
                returnToMySpots = s.phase is Phase.MySpots || ((s.phase is Phase.Detail || s.phase is Phase.Designated) && returnToMySpots)
                clearSelection()
                Phase.Designated(spot)
            }
            s.phase is Phase.Results -> s.phase
            s.phase is Phase.MySpots -> s.phase
            s.phase is Phase.Detail && returnToResults != null -> {
                clearSelection()
                returnToResults!!.also { returnToResults = null }
            }
            (s.phase is Phase.Detail || s.phase is Phase.Designated) && returnToMySpots -> {
                if (s.phase is Phase.Detail) clearSelection()
                returnToMySpots = false
                Phase.MySpots
            }
            else -> {
                returnToResults = null
                returnToMySpots = false
                Phase.Browse
            }
        }
        _state.update { it.copy(phase = nextPhase) }
        syncMarkers()
        syncResultSet()
        // The selected point's sheet stands taller than the browse sheet: glide the pin clear of it,
        // or a spot tapped low on the map ends up under its own sheet.
        if (spot != null) mapCall("map.fly_to", buildJsonObject { put("east", spot.x); put("north", spot.y) })
    }

    /** 指定した場所 → ここへ案内: a route from where the traveller is to the pinned spot. */
    fun directionsToPoint() {
        val spot = state.value.phase as? Phase.Designated ?: return
        replanPreview(Phase.Preview(RouteEndpoint.CurrentLocation, RouteEndpoint.Picked(spot.point), RouteProfile.Fastest, state.value.preferIndoor))
    }

    /** 指定した場所 → ここから出発: the pinned spot becomes the start, and search opens for where to go. */
    fun startFromPoint() {
        val spot = state.value.phase as? Phase.Designated ?: return
        replanPreview(Phase.Preview(RouteEndpoint.Picked(spot.point), RouteEndpoint.CurrentLocation, RouteProfile.Fastest, state.value.preferIndoor))
        editEndpoint(RouteEndpointSlot.Destination)
    }

    /** The system back gesture or a sheet's close button: one step up the flow. Returns false at the top. */
    fun back(): Boolean {
        val s = state.value
        when (val phase = s.phase) {
            Phase.Browse -> if (s.teleportArmed) _state.update { it.copy(teleportArmed = false) } else return false
            is Phase.Search -> when (val purpose = phase.purpose) {
                SearchPurpose.Browse -> _state.update { it.copy(phase = Phase.Browse) }
                is SearchPurpose.PickEndpoint -> _state.update { it.copy(phase = purpose.returnTo) }
            }
            is Phase.PickOnMap -> _state.update { it.copy(phase = phase.returnTo) }
            is Phase.Results -> {
                returnToResults = null
                returnToMySpots = false
                _state.update { it.copy(phase = Phase.Browse) }
            }
            Phase.MySpots -> {
                returnToResults = null
                returnToMySpots = false
                _state.update { it.copy(phase = Phase.Browse) }
            }
            is Phase.Detail -> {
                // The place is closed: its label and its room are no longer picked out.
                clearSelection()
                val saved = returnToResults
                when {
                    saved != null -> {
                        returnToResults = null
                        returnToMySpots = false
                        _state.update { it.copy(phase = saved) }
                    }
                    returnToMySpots -> {
                        returnToMySpots = false
                        _state.update { it.copy(phase = Phase.MySpots) }
                    }
                    else -> _state.update { it.copy(phase = Phase.Browse) }
                }
            }
            // The pin goes with its sheet (syncMarkers below).
            is Phase.Designated -> {
                returnToResults = null
                if (returnToMySpots) {
                    returnToMySpots = false
                    _state.update { it.copy(phase = Phase.MySpots) }
                } else {
                    _state.update { it.copy(phase = Phase.Browse) }
                }
            }
            is Phase.Preview -> {
                clearRoute()
                showStationPlan()
                val dest = phase.destination as? RouteEndpoint.Place
                if (dest != null) {
                    mapCall("map.focus_poi", buildJsonObject {
                        put("poi_id", dest.poi.poiId)
                        put("select", true)
                    })
                    _state.update { it.copy(phase = Phase.Detail(dest.poi)) }
                } else {
                    _state.update { it.copy(phase = Phase.Browse) }
                }
            }
            is Phase.Navigating -> when {
                phase.optionsOpen -> setNavOptionsOpen(false)
                !phase.following -> setFollowing(true)
                else -> return false
            }
        }
        syncMarkers()
        syncResultSet()
        return true
    }

    // ── Route preview ────────────────────────────────────────────────────

    fun directions(destination: Poi, profile: RouteProfile = RouteProfile.Fastest) {
        replanPreview(
            Phase.Preview(
                origin = RouteEndpoint.CurrentLocation,
                destination = RouteEndpoint.Place(destination),
                profile = profile,
                preferIndoor = state.value.preferIndoor,
            ),
        )
    }

    /**
     * Place detail → ここから出発: the place becomes the route's start, and search opens for where to go,
     * as on a dropped pin or a saved spot. It never moves the traveller; the demo teleport is the
     * Menu's "move start point" instead.
     */
    fun startFromHere(poi: Poi) {
        replanPreview(Phase.Preview(RouteEndpoint.Place(poi), RouteEndpoint.CurrentLocation, RouteProfile.Fastest, state.value.preferIndoor))
        editEndpoint(RouteEndpointSlot.Destination)
    }

    fun setProfile(profile: RouteProfile) {
        val phase = state.value.phase as? Phase.Preview ?: return
        val updated = phase.copy(profile = profile)
        _state.update { it.copy(phase = updated) }
        if (!updated.sameEndpoints) showProfile(profile)
    }

    fun setPreferIndoor(preferIndoor: Boolean) {
        _state.update { it.copy(preferIndoor = preferIndoor) }
        val phase = state.value.phase as? Phase.Preview ?: return
        replanPreview(phase.copy(preferIndoor = preferIndoor))
    }

    fun swapEndpoints() {
        val phase = state.value.phase as? Phase.Preview ?: return
        replanPreview(phase.copy(origin = phase.destination, destination = phase.origin))
    }

    private fun applyEndpoint(preview: Phase.Preview, slot: RouteEndpointSlot, endpoint: RouteEndpoint) {
        val next = when (slot) {
            RouteEndpointSlot.Origin -> preview.copy(origin = endpoint)
            RouteEndpointSlot.Destination -> preview.copy(destination = endpoint)
        }
        replanPreview(next)
    }

    private fun replanPreview(preview: Phase.Preview) {
        returnToResults = null
        returnToMySpots = false
        endedNavSnapshot = null
        val s = state.value
        val needsOrigin = (preview.origin is RouteEndpoint.CurrentLocation || preview.destination is RouteEndpoint.CurrentLocation) &&
            !s.canUseCurrentLocation
        if (needsOrigin) {
            clearRoute()
            _state.update { it.copy(phase = preview.copy(options = emptyMap(), floors = emptyList(), leg = null, needsOrigin = true)) }
            syncMarkers()
            syncResultSet()
            return
        }
        if (preview.sameEndpoints) {
            clearRoute()
            _state.update { it.copy(phase = preview.copy(options = emptyMap(), floors = emptyList(), leg = null, needsOrigin = false)) }
            syncMarkers()
            syncResultSet()
            return
        }
        // All profiles as previews (no guidance) for the profile switcher, then the chosen one as the active route.
        val options = RouteProfile.entries
            .associateWith { plan(preview.origin, preview.destination, it, preview.preferIndoor, guidance = false) }
            .filterValues { it != null }
            .mapValues { it.value!! }
        _state.update { it.copy(phase = preview.copy(options = options, needsOrigin = false)) }
        showProfile(preview.profile)
        syncResultSet()
    }

    private fun showProfile(profile: RouteProfile) {
        val phase = state.value.phase as? Phase.Preview ?: return
        if (phase.sameEndpoints) return
        // A refused step-free request ends the active route: the map shows no ribbon, never a stepped one.
        val active = plan(phase.origin, phase.destination, profile, phase.preferIndoor, guidance = true)
        if (active?.outcome == "step_free_blocked_by_outage") {
            pulseStepFreeBlocked()
        }
        if (active != null && (!active.isRoute || active.guidance != null)) {
            _state.update { s -> s.copy(phase = phase.copy(options = phase.options + (profile to active))) }
        } else {
            clearRoute()
            if (profile in phase.options) {
                _state.update { s -> s.copy(phase = phase.copy(options = phase.options - profile)) }
            }
        }
        previewMoved = false
        val routed = active?.isRoute == true && active.guidance != null
        if (routed) {
            // The whole trip in 3D first; the 2D plan pages through it a storey at a time (setMapMode).
            setMode(threeD = true)
            mapCall("map.frame_route", null)
        }
        val floors = if (routed) routeFloors() else emptyList()
        _state.update { s -> (s.phase as? Phase.Preview)?.let { s.copy(phase = it.copy(floors = floors, leg = null)) } ?: s }
        syncMarkers()
    }

    /** The legs of the session's active route, as the map reports them. */
    private fun routeFloors(): List<RouteFloor> =
        mapCall("map.route_floors", null)?.let { runCatching { decode<RouteFloors>(it).floors }.getOrNull() }.orEmpty()

    /**
     * Pages the 2D plan of a previewed route to leg [leg]: its storey, framed on that stretch, with the
     * floor-change bubbles at its landings. Out of range, nothing changes.
     */
    fun showRouteLeg(leg: Int) {
        val preview = state.value.phase as? Phase.Preview ?: return
        if (leg !in preview.floors.indices) return
        mapCall("map.show_route_floor", buildJsonObject { put("leg_index", leg) })
        previewMoved = false
        _state.update { it.copy(phase = preview.copy(leg = leg)) }
        syncMarkers()
    }

    // ── My Spots (PR-F11) ────────────────────────────────────────────────

    fun openMySpots() {
        when (val phase = state.value.phase) {
            is Phase.Navigating -> endNav()
            is Phase.Preview, is Phase.PickOnMap -> {
                clearRoute()
                showStationPlan()
            }
            is Phase.Search -> if (phase.purpose is SearchPurpose.PickEndpoint) {
                clearRoute()
                showStationPlan()
            }
            is Phase.Detail -> clearSelection()
            else -> Unit
        }
        returnToResults = null
        returnToMySpots = false
        refreshMySpots()
        _state.update { it.copy(phase = Phase.MySpots) }
        syncMarkers()
        syncResultSet()
    }

    fun toggleSavePoi(poi: Poi): SaveSpotResult {
        val s = state.value
        val stationId = s.station?.stationId?.takeIf { it.isNotBlank() } ?: return SaveSpotResult.LimitReached()
        val level = s.station.levels.firstOrNull { it.levelId == poi.levelId }
        val res = mySpotsStore.togglePoi(
            stationId = stationId,
            poiId = poi.poiId,
            levelId = poi.levelId,
            eastM = poi.xyz.getOrNull(0)?.takeIf { it.isFinite() } ?: 0.0,
            northM = poi.xyz.getOrNull(1)?.takeIf { it.isFinite() } ?: 0.0,
            upM = poi.xyz.getOrNull(2)?.takeIf { it.isFinite() } ?: level?.zM ?: 0.0,
            name = poi.name.get(s.lang),
        )
        refreshMySpots()
        when (res) {
            is SaveSpotResult.Saved, is SaveSpotResult.Updated -> toast(MySpotStrings.savedToast)
            is SaveSpotResult.Removed -> toast(MySpotStrings.removedToast)
            is SaveSpotResult.LimitReached -> toast(MySpotStrings.limitReached)
        }
        return res
    }

    fun toggleSavePoint(point: PickedPoint): SaveSpotResult {
        val s = state.value
        val stationId = s.station?.stationId?.takeIf { it.isNotBlank() } ?: return SaveSpotResult.LimitReached()
        val defaultName = point.label?.takeIf { it.isNotBlank() }
            ?: point.floorShortName?.takeIf { it.isNotBlank() }?.let { "${Str.selectedPoint.get(s.lang)} · $it" }
            ?: Str.selectedPoint.get(s.lang)
        val upM = s.station.levels.firstOrNull { it.levelId == point.levelId }?.zM
            ?: s.station.floors.firstOrNull { point.levelId in it.levelIds || it.canonicalLevelId == point.levelId }?.zM
            ?: 0.0
        val res = mySpotsStore.togglePoint(
            stationId = stationId,
            levelId = point.levelId,
            eastM = point.x,
            northM = point.y,
            upM = upM,
            name = defaultName,
            savedSpotId = point.savedSpotId,
        )
        _state.update { cur ->
            val nextPhase = when (val p = cur.phase) {
                is Phase.Designated -> when (res) {
                    is SaveSpotResult.Saved -> Phase.Designated(p.point.copy(savedSpotId = res.spot.id, label = res.spot.name))
                    is SaveSpotResult.Updated -> Phase.Designated(p.point.copy(savedSpotId = res.spot.id, label = res.spot.name))
                    is SaveSpotResult.Removed -> Phase.Designated(p.point.copy(savedSpotId = null, label = null))
                    is SaveSpotResult.LimitReached -> p
                }
                is Phase.Navigating -> {
                    val picked = (p.destination as? RouteEndpoint.Picked)?.point
                    if (picked != null && picked.levelId == point.levelId && kotlin.math.hypot(picked.x - point.x, picked.y - point.y) < 0.5) {
                        val updatedPoint = when (res) {
                            is SaveSpotResult.Saved -> picked.copy(savedSpotId = res.spot.id, label = res.spot.name)
                            is SaveSpotResult.Updated -> picked.copy(savedSpotId = res.spot.id, label = res.spot.name)
                            is SaveSpotResult.Removed -> picked.copy(savedSpotId = null, label = null)
                            is SaveSpotResult.LimitReached -> picked
                        }
                        p.copy(destination = RouteEndpoint.Picked(updatedPoint))
                    } else {
                        p
                    }
                }
                else -> p
            }
            cur.copy(phase = nextPhase)
        }
        refreshMySpots()
        when (res) {
            is SaveSpotResult.Saved, is SaveSpotResult.Updated -> toast(MySpotStrings.savedToast)
            is SaveSpotResult.Removed -> toast(MySpotStrings.removedToast)
            is SaveSpotResult.LimitReached -> toast(MySpotStrings.limitReached)
        }
        return res
    }

    fun renameMySpot(spotId: String, newName: String): MySpot? {
        val updated = mySpotsStore.rename(spotId, newName) ?: return null
        _state.update { cur ->
            val nextPhase = when (val p = cur.phase) {
                is Phase.Designated -> if (p.point.savedSpotId == spotId) Phase.Designated(p.point.copy(label = updated.name)) else p
                else -> p
            }
            cur.copy(phase = nextPhase)
        }
        refreshMySpots()
        toast(MySpotStrings.renamedToast)
        return updated
    }

    fun removeMySpot(spotId: String): MySpot? {
        val removed = mySpotsStore.remove(spotId) ?: return null
        _state.update { cur ->
            val nextPhase = when (val p = cur.phase) {
                is Phase.Designated -> if (p.point.savedSpotId == spotId) Phase.Designated(p.point.copy(savedSpotId = null, label = null)) else p
                else -> p
            }
            cur.copy(phase = nextPhase)
        }
        refreshMySpots()
        toast(MySpotStrings.removedToast)
        return removed
    }

    fun openSavedSpot(spotId: String) {
        val s = state.value
        val resolved = s.mySpots.firstOrNull { it.spot.id == spotId } ?: return
        if (s.teleportArmed) {
            val at = if (resolved.poi != null) {
                buildJsonObject { put("poi_id", resolved.poi.poiId) }
            } else {
                buildJsonObject {
                    put("x", resolved.eastM)
                    put("y", resolved.northM)
                    if (resolved.resolvedLevelId.isNotBlank()) put("level_id", resolved.resolvedLevelId)
                }
            }
            if (pinAt(at)) {
                _state.update { it.copy(teleportArmed = false) }
                toast(Str.teleportedToast)
            }
            return
        }
        if (s.phase is Phase.Navigating) return
        val pickOnMap = s.phase as? Phase.PickOnMap
        if (pickOnMap != null) {
            applyEndpoint(pickOnMap.returnTo, pickOnMap.slot, resolved.toRouteEndpoint())
            return
        }
        val pickPurpose = (s.phase as? Phase.Search)?.purpose as? SearchPurpose.PickEndpoint
        if (pickPurpose != null) {
            applyEndpoint(pickPurpose.returnTo, pickPurpose.slot, resolved.toRouteEndpoint())
            return
        }
        if (s.phase is Phase.Preview) {
            clearRoute()
            showStationPlan()
        }
        if (resolved.poi != null) {
            selectPoi(resolved.poi.poiId)
            return
        }
        returnToResults = null
        returnToMySpots = s.phase is Phase.MySpots || ((s.phase is Phase.Detail || s.phase is Phase.Designated) && returnToMySpots)
        clearSelection()
        focusLevel(resolved.resolvedLevelId)
        _state.update { it.copy(phase = Phase.Designated(resolved.toPickedPoint())) }
        syncMarkers()
        syncResultSet()
        mapCall("map.fly_to", buildJsonObject {
            put("east", resolved.eastM)
            put("north", resolved.northM)
        })
    }

    fun routeToSavedSpot(spotId: String, profile: RouteProfile = RouteProfile.Fastest) {
        val resolved = state.value.mySpots.firstOrNull { it.spot.id == spotId } ?: return
        replanPreview(
            Phase.Preview(
                origin = RouteEndpoint.CurrentLocation,
                destination = resolved.toRouteEndpoint(),
                profile = profile,
                preferIndoor = state.value.preferIndoor,
            ),
        )
    }

    fun startFromSavedSpot(spotId: String) {
        val resolved = state.value.mySpots.firstOrNull { it.spot.id == spotId } ?: return
        replanPreview(
            Phase.Preview(
                origin = resolved.toRouteEndpoint(),
                destination = RouteEndpoint.CurrentLocation,
                profile = RouteProfile.Fastest,
                preferIndoor = state.value.preferIndoor,
            ),
        )
        editEndpoint(RouteEndpointSlot.Destination)
    }

    fun selectSavedSpotForEndpoint(spotId: String) {
        val s = state.value
        val purpose = (s.phase as? Phase.Search)?.purpose as? SearchPurpose.PickEndpoint ?: return
        val resolved = s.mySpots.firstOrNull { it.spot.id == spotId } ?: return
        applyEndpoint(purpose.returnTo, purpose.slot, resolved.toRouteEndpoint())
    }

    private fun focusLevel(levelId: String) {
        if (levelId.isNotBlank()) {
            mapCall("map.set_floor", buildJsonObject { put("level_id", levelId) })
        }
    }

    private fun refreshMySpots() {
        val s = state.value
        val resolved = mySpotsStore.resolveAll(s.station, s.pois)
        _state.update { it.copy(mySpots = resolved) }
        syncMarkers()
    }

    /** A tap on a marker the shell drew: a floor-change bubble pages the route, or a saved star opens that spot. */
    fun onMarkerTap(id: Int) {
        if (id >= MARKER_SAVED_SPOT_BASE) {
            val spotId = state.value.markers.firstOrNull { it.id == id }?.spotId ?: return
            openSavedSpot(spotId)
            return
        }
        val preview = state.value.phase as? Phase.Preview ?: return
        val leg = preview.leg ?: return
        when (id) {
            MARKER_NEXT -> showRouteLeg(leg + 1)
            MARKER_BACK -> showRouteLeg(leg - 1)
        }
    }

    /** The markers the phase calls for, plus star markers for all saved spots on the active station. */
    private fun wantedMarkers(): List<MapMarker> {
        val s = state.value
        val phaseMarkers = when (val phase = s.phase) {
            is Phase.Designated -> listOf(
                MapMarker(MARKER_DESIGNATED, MarkerKind.DesignatedPoint, phase.point.levelId, phase.point.x, phase.point.y),
            )
            is Phase.Preview -> {
                val floor = phase.leg?.let { phase.floors.getOrNull(it) }
                listOfNotNull(
                    floor?.nextAnchor?.let { a ->
                        MapMarker(MARKER_NEXT, MarkerKind.TransitionNext, floor.levelId, a.eastM, a.northM, phase.floors.getOrNull(floor.legIndex + 1)?.shortName)
                    },
                    floor?.prevAnchor?.let { a ->
                        MapMarker(MARKER_BACK, MarkerKind.TransitionBack, floor.levelId, a.eastM, a.northM, phase.floors.getOrNull(floor.legIndex - 1)?.shortName)
                    },
                )
            }
            else -> emptyList()
        }
        val savedMarkers = s.mySpots.mapIndexedNotNull { idx, r ->
            if (r.resolvedLevelId.isBlank() || !r.eastM.isFinite() || !r.northM.isFinite()) return@mapIndexedNotNull null
            MapMarker(
                id = MARKER_SAVED_SPOT_BASE + idx,
                kind = MarkerKind.SavedSpot,
                levelId = r.resolvedLevelId,
                eastM = r.eastM,
                northM = r.northM,
                floorName = r.floorShortName,
                spotId = r.spot.id,
                label = r.spot.name,
            )
        }
        return phaseMarkers + savedMarkers
    }

    /** Hands the map the markers the phase calls for, when they changed. */
    private fun syncMarkers() {
        val wanted = wantedMarkers()
        if (state.value.markers != wanted) _state.update { it.copy(markers = wanted) }
        if (wanted == sentMarkers) return
        sentMarkers = wanted
        mapCall("map.set_markers", buildJsonObject {
            putJsonArray("markers") {
                for (m in wanted) {
                    addJsonObject {
                        put("id", m.id)
                        put("class", m.kind.wire)
                        put("level_id", m.levelId)
                        put("east_m", m.eastM)
                        put("north_m", m.northM)
                    }
                }
            }
        })
    }

    private fun wantedResultSet(): List<String> = when (val phase = state.value.phase) {
        is Phase.Results -> phase.results.map { it.poiId }
        is Phase.Detail -> returnToResults?.results?.map { it.poiId }.orEmpty()
        else -> emptyList()
    }

    /** Hands the map the active result-set POI IDs whenever they change. */
    private fun syncResultSet() {
        val wanted = wantedResultSet()
        if (wanted == sentResultSet) return
        sentResultSet = wanted
        mapCall("map.set_result_set", buildJsonObject {
            putJsonArray("poi_ids") {
                for (id in wanted) add(id)
            }
        })
    }

    /**
     * The host attached this controller's map for the first time, and its first viewport framed the whole station.
     * True when the blue dot [load] opened on is still to be shown, as Locate does: the host then leaves the framing
     * alone. It is shown now if the sheet has settled for this station, else when it does ([onLayoutSettled]). Once
     * per map: a later attach keeps whatever the traveller looks at.
     */
    fun onMapAttached(): Boolean {
        if (openingView == null) return false
        mapAttached = true
        showOpeningView()
        return true
    }

    /**
     * The sheet rests at a detent of this controller's phase, and the map has the room it leaves. A map attached
     * before (a package opened over another one's sheet) adopted the old sheet's room, so the blue dot waits for this.
     */
    fun onLayoutSettled() {
        laidOut = true
        showOpeningView()
    }

    private fun showOpeningView() {
        if (!mapAttached || !laidOut) return
        val here = openingView ?: return
        openingView = null
        // A jump shows its place where the last framing put the focus, and a short free area is not framed again
        // when the padding changes: frame the station in the room the sheet leaves now, then go to the blue dot.
        mapCall("map.frame_station", buildJsonObject { })
        showHere(here)
    }

    /**
     * The core does not re-frame when the viewport changes: a preview framed while the sheet was still
     * growing would leave the route's start under it. Frame the previewed route again for the new room,
     * unless the user has since moved the map: then the view they chose stays until the route changes.
     */
    fun onViewportChanged() {
        if (previewMoved) return
        val preview = state.value.phase as? Phase.Preview ?: return
        if (preview.selected?.isRoute != true) return
        val leg = preview.leg?.takeIf { !threeD }
        if (leg != null) mapCall("map.show_route_floor", buildJsonObject { put("leg_index", leg) }) else mapCall("map.frame_route", null)
    }

    private fun plan(
        origin: RouteEndpoint,
        destination: RouteEndpoint,
        profile: RouteProfile,
        preferIndoor: Boolean,
        guidance: Boolean,
    ): RoutePlan? {
        val s = state.value
        val floorName = { levelId: String? -> s.station?.levels?.firstOrNull { it.levelId == levelId }?.shortName ?: "—" }
        val from = endpointJson(origin, s) ?: return null
        val to = endpointJson(destination, s) ?: return null
        val payload = buildJsonObject {
            put("from", from)
            put("to", to)
            put("profile", profile.wire)
            put("prefer_indoor", preferIndoor)
            put("now_unix_ms", now())
            put("guidance", guidance)
            if (guidance) {
                val originLabel = origin.l10n(floorName)
                val destLabel = destination.l10n(floorName)
                putJsonObject("labels") {
                    putJsonObject("origin") {
                        put("ja", originLabel.ja)
                        put("en", originLabel.en)
                    }
                    putJsonObject("destination") {
                        put("ja", destLabel.ja)
                        put("en", destLabel.en)
                    }
                }
            }
        }
        return runCatching { decode<RoutePlan>(mirrored("route.plan", payload)) }.getOrNull()
    }

    /** Null for the current location without a position fix: no stand-in is routed from or to. */
    private fun endpointJson(endpoint: RouteEndpoint, s: UiState): JsonObject? = when (endpoint) {
        RouteEndpoint.CurrentLocation -> positionJson(s.here)
        is RouteEndpoint.Place -> buildJsonObject { put("poi_id", endpoint.poi.poiId) }
        is RouteEndpoint.Picked -> buildJsonObject {
            put("x", endpoint.point.x)
            put("y", endpoint.point.y)
            put("level_id", endpoint.point.levelId)
        }
    }

    private fun positionJson(here: Estimate?): JsonObject? {
        val xyz = here?.xyz
        val levelId = here?.levelId
        if (xyz == null || xyz.size < 2 || levelId == null) return null
        return buildJsonObject {
            put("x", xyz[0])
            put("y", xyz[1])
            put("level_id", levelId)
        }
    }

    // ── Navigation ───────────────────────────────────────────────────────

    fun startNav() {
        val s = state.value
        val phase = s.phase as? Phase.Preview ?: return
        if (phase.sameEndpoints) return
        val plan = phase.selected?.takeIf { it.isRoute && it.guidance != null } ?: return
        endedNavSnapshot = null
        resetGuidance()
        val demoPlaying = s.autoWalk && s.isDemo
        val walk = DemoWalk(totalM = plan.guidance!!.totalM, playing = demoPlaying, speed = s.walkSpeed)
        followedLevel = null
        hudPublishAccumS = 0.0
        navTickAccumS = 0.0
        liveWalk = walk
        liveHere = s.here
        liveProgress = null

        val started = navCall("nav.start", buildJsonObject {
            put("mode", "live")
            put("locale", s.lang.code)
            put("voice", effectiveVoiceMode())
            put("profile", phase.profile.wire)
            put("prefer_indoor", phase.preferIndoor)
            put("demo_speed", s.walkSpeed.toDouble())
            put("now_ms", timestamp())
        })
        if (started == null || started.refused) {
            refuseStaleStart(started, phase)
            return
        }
        liveNav = started.nav

        val resolvedOrigin = resolveNavOrigin(phase.origin, s.here)
        _state.update {
            it.copy(
                phase = Phase.Navigating(
                    destination = phase.destination,
                    profile = phase.profile,
                    plan = started.guidance?.let { replanned -> plan.copy(guidance = replanned) } ?: plan,
                    walk = walk,
                    nav = liveNav,
                    preferIndoor = phase.preferIndoor,
                    origin = phase.origin,
                    resolvedOrigin = resolvedOrigin,
                    routeRevision = started.routeRevision,
                ),
            )
        }
        started.guidance?.let { adoptGuidance(it, started.routeRevision, progressM = 0.0) }
        refreshRouteWarnings(announceAdded = false)
        dispatchCues(liveNav)
        setMode(threeD = true)
        syncMarkers()
        // The demo traveller is put at the start; a live one stays where the sensors or their own fix put them.
        if (s.isDemo) scrub(0.0, forcePublish = true) else follow()
        if (!walk.playing && s.isDemo && liveNav?.phase?.isArrived != true) {
            navCall("nav.pause", buildJsonObject { put("now_ms", timestamp()) })?.nav?.let { paused ->
                liveNav = paused
                _state.update { st ->
                    val cur = st.phase as? Phase.Navigating ?: return@update st
                    st.copy(phase = cur.copy(nav = paused))
                }
                dispatchCues(paused)
            }
        }
        syncSensorsForNavigation()
        maybeRecordEngineSnapshot(force = true)
    }

    /**
     * Advances the demo walk by `dtS` seconds of wall time.
     * Drives `position.scrub` + `map.fly_to` smoothly at frame rate, while publishing
     * UI state updates atomically at ~5 Hz (or immediately on step/banner/floor/phase change)
     * so Compose never recomposes twice per frame.
     */
    fun tick(dtS: Double) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        val curWalk = liveWalk ?: phase.walk
        val nextWalk = curWalk.advance(dtS)
        if (nextWalk == curWalk) {
            // Time-driven Rust Trip heartbeat (~4 Hz) when paused or stationary.
            navTickAccumS += dtS.coerceAtLeast(0.0)
            if (navTickAccumS >= NAV_TICK_INTERVAL_S) {
                navTickAccumS = 0.0
                navHeartbeat()
            }
            return
        }
        liveWalk = nextWalk
        navTickAccumS = 0.0
        hudPublishAccumS += dtS.coerceAtLeast(0.0)
        val forcePublish = nextWalk.arrived ||
            nextWalk.playing != curWalk.playing ||
            hudPublishAccumS >= HUD_PUBLISH_INTERVAL_S
        scrub(nextWalk.progressM, forcePublish = forcePublish)
    }

    /** `nav.tick`: the trip's time-driven state, and the route revision the core holds now. */
    private fun navHeartbeat() {
        val ticked = navCall("nav.tick", buildJsonObject { put("now_ms", timestamp()) })
        val nextNav = ticked?.nav
        syncRouteRevision(ticked?.routeRevision, ticked?.guidance, progressM = nextNav?.progressM)
        if (nextNav != null) {
            val significant = navChangedSignificantly(liveNav, nextNav)
            liveNav = nextNav
            if (significant) {
                _state.update { s ->
                    val cur = s.phase as? Phase.Navigating ?: return@update s
                    s.copy(phase = cur.copy(nav = nextNav))
                }
            }
            dispatchCues(nextNav)
        }
    }

    /** Plays or pauses the walk; playing after arrival walks the route again from the start. */
    fun setPlaying(playing: Boolean) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        // A withdrawn route has nothing to walk until another replaces it.
        if (playing && phase.plan.guidance == null) return
        val curWalk = liveWalk ?: phase.walk
        val replay = playing && (phase.arrived || curWalk.arrived)
        // The demo walk moves a made-up traveller: live mode never plays it.
        val walkPlays = playing && state.value.isDemo
        val walk = if (replay) curWalk.copy(progressM = 0.0, playing = walkPlays) else curWalk.copy(playing = walkPlays)
        liveWalk = walk
        hudPublishAccumS = 0.0
        if (replay) {
            resetGuidance()
            val s = state.value
            val started = navCall("nav.start", buildJsonObject {
                put("mode", "live")
                put("locale", s.lang.code)
                put("voice", effectiveVoiceMode())
                put("profile", phase.profile.wire)
                put("prefer_indoor", phase.preferIndoor)
                put("demo_speed", s.walkSpeed.toDouble())
                put("now_ms", timestamp())
            })
            if (started == null || started.refused) {
                closeTripToPreview(started, phase)
                return
            }
            started.nav?.let { liveNav = it }
            _state.update { st ->
                val cur = st.phase as? Phase.Navigating ?: return@update st
                st.copy(phase = cur.copy(walk = walk, nav = liveNav, following = cur.following || replay))
            }
            syncRouteRevision(started.routeRevision, started.guidance, progressM = 0.0)
            dispatchCues(started.nav)
            // The map may have been left on another storey since arrival: follow from scratch.
            followedLevel = null
            if (state.value.isDemo) scrub(0.0, forcePublish = true) else follow()
        } else {
            if (!playing) onCancelSpeech()
            val res = if (playing) {
                if (liveNav?.phase?.isPaused == true) navCall("nav.resume", buildJsonObject { put("now_ms", timestamp()) }) else null
            } else {
                if (liveNav != null && liveNav?.phase?.isPaused != true && liveNav?.phase?.isArrived != true) {
                    navCall("nav.pause", buildJsonObject { put("now_ms", timestamp()) })
                } else null
            }
            if (res?.nav != null) liveNav = res.nav
            _state.update { st ->
                val cur = st.phase as? Phase.Navigating ?: return@update st
                st.copy(
                    here = liveHere ?: st.here,
                    phase = cur.copy(walk = walk, progress = liveProgress ?: cur.progress, nav = liveNav ?: cur.nav),
                )
            }
            dispatchCues(res?.nav)
        }
        syncSensorsForNavigation()
    }

    fun navPause() = setPlaying(false)

    fun navResume() = setPlaying(true)

    fun setSpeed(speed: Float) {
        val clamped = speed.coerceIn(DemoWalk.MIN_SPEED, DemoWalk.MAX_SPEED)
        _state.update { it.copy(walkSpeed = clamped) }
        val phase = state.value.phase as? Phase.Navigating ?: return
        val nextWalk = (liveWalk ?: phase.walk).withSpeed(clamped)
        liveWalk = nextWalk
        val res = navCall("nav.set_options", buildJsonObject {
            put("demo_speed", clamped.toDouble())
            put("now_ms", timestamp())
        })
        if (res?.nav != null) liveNav = res.nav
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = cur.copy(walk = nextWalk, nav = liveNav ?: cur.nav))
        }
        dispatchCues(res?.nav)
    }

    fun setAutoWalk(auto: Boolean) = _state.update { it.copy(autoWalk = auto) }

    /** Scrubs the Demo Walk to [progressM] metres when opt-in developer demo controls are shown. */
    fun scrubDemoProgress(progressM: Double) {
        if (!state.value.isDemo) return
        val phase = state.value.phase as? Phase.Navigating ?: return
        val curWalk = liveWalk ?: phase.walk
        val clamped = progressM.coerceIn(0.0, curWalk.totalM)
        val nextWalk = curWalk.copy(progressM = clamped, playing = if (clamped >= curWalk.totalM) false else curWalk.playing)
        liveWalk = nextWalk
        hudPublishAccumS = 0.0
        scrub(clamped, forcePublish = true)
    }

    fun setNavOptionsOpen(open: Boolean) {
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = cur.copy(optionsOpen = open))
        }
    }

    fun toggleNavOptions() {
        val cur = state.value.phase as? Phase.Navigating ?: return
        setNavOptionsOpen(!cur.optionsOpen)
    }

    fun navStepNext() = navStep("nav.step_through.next")

    fun navStepPrev() = navStep("nav.step_through.prev")

    private fun navStep(method: String) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        val res = navCall(method, buildJsonObject { put("now_ms", timestamp()) }) ?: return
        val nextNav = res.nav ?: return
        liveNav = nextNav
        val curWalk = liveWalk ?: phase.walk
        val steppedWalk = curWalk.copy(progressM = nextNav.progressM.coerceIn(0.0, curWalk.totalM), playing = false)
        liveWalk = steppedWalk
        hudPublishAccumS = 0.0
        dispatchCues(nextNav)
        scrub(steppedWalk.progressM, forcePublish = true)
    }

    fun confirmFloor(levelId: String) {
        if (state.value.phase !is Phase.Navigating) return
        val ts = timestamp()
        if (state.value.tripRecordingEnabled) {
            tripRecorder?.recordConfirmFloor(levelId, ts)
        }
        val res = confirmNavFloor(levelId, ts) ?: return
        applyNavReplanResponse(res)
        mapCall("map.set_floor", buildJsonObject { put("level_id", levelId) })
        followedLevel = levelId
    }

    /**
     * `nav.confirm_floor`, or null when the core could not place the traveller on that floor
     * (no walkable node near them there, or no position at all). Position, trip and route are
     * then unchanged, so neither is the map: the Fix sheet asks for a landmark or a new pin.
     */
    private fun confirmNavFloor(levelId: String, nowMs: Long): NavResponse? =
        runCatching {
            decode<NavResponse>(mirrored("nav.confirm_floor", buildJsonObject {
                put("level_id", levelId)
                put("now_ms", nowMs)
            }))
        }.onFailure { openFixSheet() }.getOrNull()

    /**
     * 1-tap `"Arrived on {floor}"` confirmation during active vertical transitions or browse-mode `suggested_level_id`:
     * locks the floor via `position.confirm_floor`, records the event, and advances nav state if navigating.
     */
    fun confirmArrivedFloor(levelId: String) {
        val ts = timestamp()
        if (state.value.tripRecordingEnabled) {
            tripRecorder?.recordConfirmFloor(levelId, ts)
        }
        val payload = buildJsonObject {
            put("level_id", levelId)
            put("timestamp_ms", ts)
        }
        runCatching {
            decode<PositionResult>(mirrored("position.confirm_floor", payload))
        }.getOrNull()?.let { posResult ->
            recordFieldTraceUserFix("confirm_floor", payload)
            applyPositionResult(posResult, forcePublish = true)
            maybeRecordEngineSnapshot(force = true)
        }
        if (state.value.phase is Phase.Navigating) {
            val res = confirmNavFloor(levelId, timestamp()) ?: return
            applyNavReplanResponse(res)
            mapCall("map.set_floor", buildJsonObject { put("level_id", levelId) })
            followedLevel = levelId
            follow()
        } else {
            mapCall("map.set_floor", buildJsonObject { put("level_id", levelId) })
            toast(Str.positionUpdatedToast)
        }
    }

    // ── Fix Sheet, Dialogs, Locate & Compass ─────────────────────────────

    fun openFixSheet() {
        val picks = runCatching { decode<QuickPicksResult>(session.call("position.quick_picks", "")).picks }.getOrDefault(emptyList())
        _state.update { it.copy(quickPicks = picks, fixSheetOpen = true, noPositionDialogOpen = false) }
    }

    fun closeFixSheet() {
        _state.update { it.copy(fixSheetOpen = false) }
    }

    fun dismissNoPositionDialog() {
        _state.update { it.copy(noPositionDialogOpen = false) }
    }

    fun openZoneDialog() {
        _state.update { it.copy(zoneDialogOpen = true) }
    }

    fun dismissZoneDialog() {
        _state.update { it.copy(zoneDialogOpen = false) }
    }

    /** "Clear location" in the Fix Location sheet: asks before the fix is dropped. */
    fun requestClearPosition() {
        _state.update { it.copy(fixSheetOpen = false, clearPositionConfirmOpen = true) }
    }

    fun dismissClearPositionConfirm() {
        _state.update { it.copy(clearPositionConfirmOpen = false) }
    }

    fun confirmClearPosition() {
        _state.update { it.copy(clearPositionConfirmOpen = false) }
        clearPosition()
    }

    /** Clears the current position (`position.reset`) so no-position honesty UX takes over cleanly. */
    fun clearPosition() {
        forgetPosition()
        recordFieldTraceUserFix("clear", buildJsonObject {})
    }

    /** Drops the position fix without it being the traveller's doing. */
    private fun forgetPosition() {
        runCatching { mirrored("position.reset", buildJsonObject {}) }
        hereIsSynthetic = false
        liveHere = null
        followedLevel = null
        _state.update { s ->
            val phase = s.phase
            val updatedPhase = when (phase) {
                is Phase.Results -> phase.copy(
                    results = phase.results.map { it.copy(walkS = null, walkM = null) }.sortedBy { it.name.get(s.lang) },
                )
                is Phase.Search -> phase.copy(
                    results = phase.results.map { it.copy(walkS = null, walkM = null) }.sortedBy { it.name.get(s.lang) },
                )
                else -> phase
            }
            s.copy(
                here = null,
                phase = updatedPhase,
                zoneDialogOpen = false,
            )
        }
        maybeRecordEngineSnapshot(force = true)
        val preview = state.value.phase as? Phase.Preview
        if (preview != null && (preview.origin is RouteEndpoint.CurrentLocation || preview.destination is RouteEndpoint.CurrentLocation)) {
            replanPreview(preview)
        }
    }

    /**
     * Locate button (`Str.locate`):
     * - During navigation: resumes following the traveller.
     * - With a position fix: switches to the traveller's floor and flies the camera there.
     * - Without a position fix: opens the No-position action-choice dialog ("Pick where I am").
     */
    fun locate() {
        val s = state.value
        if (s.phase is Phase.Navigating) {
            setFollowing(true)
            return
        }
        val here = liveHere ?: s.here
        if (here == null) {
            _state.update { it.copy(noPositionDialogOpen = true) }
            return
        }
        showHere(here)
    }

    /** The traveller's floor, and a close view centred on them. */
    private fun showHere(here: Estimate) {
        here.levelId?.let { level ->
            mapCall("map.set_floor", buildJsonObject { put("level_id", level) })
        }
        if (here.xyz.size >= 2) {
            mapCall("map.fly_to", buildJsonObject {
                put("east", here.xyz[0])
                put("north", here.xyz[1])
                put("span_m", 60.0)
            })
        }
    }

    /**
     * Compass button (`Str.northUp`): calls `map.reset_north` and shows subtle feedback.
     *
     * [is3D] is the mode the map shows now: a two-finger tilt can enter 3D without the 2D/3D button.
     * While navigating the camera keeps following the traveller, but north up: [follow] stops sending a
     * bearing until Locate or Recenter asks for heading-up again.
     */
    fun resetNorth(is3D: Boolean = threeD) {
        threeD = is3D
        mapCall("map.reset_north", buildJsonObject {})
        val target = if (is3D) REST_AZIMUTH_3D else 0.0
        _state.update { s ->
            val nav = s.phase as? Phase.Navigating
            s.copy(cameraAzimuthRad = target, phase = nav?.copy(headingUp = false) ?: s.phase)
        }
        toast(Str.northUpShort)
    }

    /** Tracks incremental azimuth deltas from two-finger twist gestures. */
    fun onGestureAzimuthDelta(dAzimuthRad: Float) {
        if (!dAzimuthRad.isFinite() || dAzimuthRad == 0f) return
        _state.update { s ->
            s.copy(cameraAzimuthRad = wrapAngleRad(s.cameraAzimuthRad + dAzimuthRad.toDouble()))
        }
    }

    fun applyQuickPick(pick: QuickPick) {
        val ts = timestamp()
        val payload = buildJsonObject {
            put("timestamp_ms", ts)
            if (!pick.poiId.isNullOrBlank()) put("poi_id", pick.poiId) else put("node_id", pick.nodeId)
        }
        val result = runCatching { decode<PositionResult>(mirrored("position.quick_pick", payload)) }.getOrNull() ?: return
        recordFieldTraceUserFix("quick_pick", payload)
        if (state.value.tripRecordingEnabled) {
            tripRecorder?.recordPin(result.estimate?.levelId ?: pick.levelId, ts)
        }
        pauseLiveWalkForManualFix(result.routeProgress?.progressM)
        _state.update { it.copy(fixSheetOpen = false, noPositionDialogOpen = false) }
        followedLevel = null
        applyPositionResult(result, forcePublish = true)
        maybeRecordEngineSnapshot(force = true)
        val preview = state.value.phase as? Phase.Preview
        if (preview != null && preview.needsOrigin) {
            replanPreview(preview)
        }
        syncSensorsForNavigation()
        toast(Str.positionUpdatedToast)
    }

    /**
     * Resolves a scanned anchor URL (`https://`, `knznav://`, `stanavi://`) or bare typed sign code
     * (`A3`, `EV-2`, `B1-N4`) through `position.scan_anchor`, locking floor & position and routing to
     * `to` if the URL specifies a destination POI in the loaded station.
     */
    fun scanAnchor(payload: String, asCode: Boolean = false): Boolean {
        val trimmed = payload.trim()
        if (trimmed.isEmpty()) return false
        val ts = timestamp()
        val currentLevelId = (liveHere ?: state.value.here)?.levelId?.takeIf { it.isNotBlank() }
        val req = buildJsonObject {
            if (asCode && !trimmed.contains("://")) {
                put("code", trimmed)
            } else {
                put("payload", trimmed)
            }
            if (currentLevelId != null) {
                put("current_level_id", currentLevelId)
            }
            put("timestamp_ms", ts)
        }
        val result = runCatching {
            decode<PositionResult>(mirrored("position.scan_anchor", req))
        }.getOrNull() ?: return false
        val est = result.estimate ?: return false
        recordFieldTraceUserFix("scan_anchor", req)
        if (state.value.tripRecordingEnabled) {
            tripRecorder?.recordPin(est.levelId ?: result.anchor?.levelId.orEmpty(), ts)
        }
        pauseLiveWalkForManualFix(result.routeProgress?.progressM)
        _state.update { s ->
            val navPhase = s.phase as? Phase.Navigating
            s.copy(
                fixSheetOpen = false,
                noPositionDialogOpen = false,
                phase = navPhase?.copy(manualPeek = false) ?: s.phase,
            )
        }
        followedLevel = null
        applyPositionResult(result, forcePublish = true)
        maybeRecordEngineSnapshot(force = true)
        if (state.value.phase !is Phase.Navigating) {
            est.levelId?.takeIf { it.isNotBlank() }?.let { level ->
                mapCall("map.set_floor", buildJsonObject { put("level_id", level) })
            }
            if (est.xyz.size >= 2) {
                mapCall("map.fly_to", buildJsonObject {
                    put("east", est.xyz[0])
                    put("north", est.xyz[1])
                    put("span_m", 60.0)
                })
            }
        }
        val preview = state.value.phase as? Phase.Preview
        if (preview != null && preview.needsOrigin) {
            replanPreview(preview)
        }
        syncSensorsForNavigation()
        toast(Str.positionUpdatedToast)
        val toPoiId = (result.to ?: result.anchor?.to)?.trim()?.takeIf { it.isNotEmpty() }
        if (toPoiId != null) {
            state.value.pois.firstOrNull { it.poiId == toPoiId }?.let { dest ->
                directions(dest)
            }
        }
        return true
    }

    /** Deep-link entry point for incoming `https://` Universal/App Links and `knznav://`/`stanavi://` URIs. */
    fun handleIncomingAnchorUrl(url: String): Boolean {
        val trimmed = url.trim()
        if (trimmed.isEmpty()) return false
        if (state.value.station == null) {
            pendingAnchorUrl = trimmed
            return false
        }
        return scanAnchor(trimmed)
    }

    fun confirmZone(paid: Boolean) {
        val ts = timestamp()
        val payload = buildJsonObject {
            put("paid", paid)
            put("timestamp_ms", ts)
        }
        val result = runCatching {
            decode<PositionResult>(mirrored("position.confirm_zone", payload))
        }.getOrNull() ?: return
        recordFieldTraceUserFix("confirm_zone", payload)
        _state.update { it.copy(fixSheetOpen = false, zoneDialogOpen = false) }
        followedLevel = null
        applyPositionResult(result, forcePublish = true)
        maybeRecordEngineSnapshot(force = true)
        toast(Str.zoneConfirmedToast)
    }

    fun startMapTeleportFromFixSheet() {
        pauseLiveWalkForManualFix()
        val walkSnapshot = liveWalk
        _state.update { s ->
            val phase = s.phase as? Phase.Navigating
            s.copy(
                fixSheetOpen = false,
                teleportArmed = true,
                phase = phase?.copy(walk = walkSnapshot ?: phase.walk) ?: s.phase,
            )
        }
        syncSensorsForNavigation()
    }

    private fun pauseLiveWalkForManualFix(rebasedProgressM: Double? = null) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        val curWalk = liveWalk ?: phase.walk
        val nextProgressM = rebasedProgressM?.coerceIn(0.0, curWalk.totalM) ?: curWalk.progressM
        liveWalk = curWalk.copy(progressM = nextProgressM, playing = false)
    }

    /** Takes the reroute on offer; on a blocked trip, "Try again" from where the traveller is. */
    fun acceptReroute() {
        if (state.value.phase !is Phase.Navigating) return
        val res = navCall("nav.reroute.accept", buildJsonObject { put("now_ms", timestamp()) }) ?: return
        applyNavReplanResponse(res)
        if (res.refused && res.nav?.phase?.isBlocked == true) {
            toast(if (res.outcome == "step_free_blocked_by_outage") Str.stepFreeBlockedNav else Str.noRouteGeneric)
        }
    }

    fun dismissReroute() {
        if (state.value.phase !is Phase.Navigating) return
        val res = navCall("nav.reroute.decline", buildJsonObject { put("now_ms", timestamp()) }) ?: return
        res.nav?.let { nextNav ->
            liveNav = nextNav
            _state.update { s ->
                val cur = s.phase as? Phase.Navigating ?: return@update s
                s.copy(phase = cur.copy(nav = nextNav))
            }
            dispatchCues(nextNav)
        }
    }

    fun confirmArrival() {
        if (state.value.phase !is Phase.Navigating) return
        val res = navCall("nav.confirm_arrival", buildJsonObject { put("now_ms", timestamp()) }) ?: return
        val nextNav = res.nav ?: return
        liveNav = nextNav
        val curWalk = liveWalk ?: (state.value.phase as? Phase.Navigating)?.walk
        val doneWalk = curWalk?.copy(progressM = curWalk.totalM, playing = false)
        if (doneWalk != null) liveWalk = doneWalk
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = cur.copy(walk = doneWalk ?: cur.walk, nav = nextNav))
        }
        dispatchCues(nextNav)
    }

    /**
     * Switches route profile or `preferIndoor` mid-trip via `nav.set_options`.
     * Preserves ADR-05: if step-free is blocked by an outage or no route satisfies the request,
     * the active trip and profile stay intact.
     */
    fun setNavOptions(profile: RouteProfile? = null, preferIndoor: Boolean? = null) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        val res = navCall("nav.set_options", buildJsonObject {
            profile?.let { put("profile", it.wire) }
            preferIndoor?.let { put("prefer_indoor", it) }
            put("now_ms", timestamp())
        }) ?: return
        val outcome = res.outcome
        if (outcome != null && outcome != "route") {
            val hadStepFreeHaptic = res.nav?.cues?.any { it.haptic == "step_free_blocked" } == true
            res.nav?.let { nextNav ->
                liveNav = nextNav
                _state.update { s ->
                    val cur = s.phase as? Phase.Navigating ?: return@update s
                    s.copy(phase = cur.copy(nav = nextNav))
                }
                dispatchCues(nextNav)
            }
            if (outcome == "step_free_blocked_by_outage" && !hadStepFreeHaptic) {
                pulseStepFreeBlocked()
            }
            toast(if (outcome == "step_free_blocked_by_outage") Str.stepFreeBlockedNav else Str.noRouteGeneric)
            return
        }
        applyNavReplanResponse(res, newProfile = profile ?: phase.profile, newPreferIndoor = preferIndoor ?: phase.preferIndoor)
    }

    /** Blocks the active transition or upcoming connector asset and reroutes mid-trip via `route.reroute_avoiding`. */
    fun blockCurrentConnector() {
        val s = state.value
        val phase = s.phase as? Phase.Navigating ?: return
        val nav = liveNav ?: phase.nav
        val assetId = nav?.transition?.assetId
            ?: phase.plan.guidance?.steps?.drop(nav?.stepIndex ?: 0)?.firstOrNull { !it.assetId.isNullOrBlank() }?.assetId
            ?: return

        val from = positionJson(liveHere ?: s.here) ?: return
        val to = endpointJson(phase.destination, s) ?: return
        val floorName = { levelId: String? ->
            s.station?.levels?.firstOrNull { it.levelId == levelId }?.shortName ?: "—"
        }
        val originLabel = RouteEndpoint.CurrentLocation.l10n(floorName)
        val destLabel = phase.destination.l10n(floorName)
        val payload = buildJsonObject {
            put("asset_id", assetId)
            putJsonObject("request") {
                put("from", from)
                put("to", to)
                put("profile", phase.profile.wire)
                put("prefer_indoor", phase.preferIndoor)
                put("now_unix_ms", now())
                put("guidance", true)
                putJsonObject("labels") {
                    putJsonObject("origin") {
                        put("ja", originLabel.ja)
                        put("en", originLabel.en)
                    }
                    putJsonObject("destination") {
                        put("ja", destLabel.ja)
                        put("en", destLabel.en)
                    }
                }
            }
        }
        val plan = runCatching { decode<RoutePlan>(mirrored("route.reroute_avoiding", payload)) }.getOrNull() ?: return

        when {
            plan.outcome == "step_free_blocked_by_outage" || plan.outcome == "no_route" -> {
                stopLiveSensorsAndRecording()
                resetGuidance()
                if (plan.outcome == "step_free_blocked_by_outage") {
                    pulseStepFreeBlocked()
                }
                // Rust's `finish()` already ended the active trip and cleared `guided`/`route`/`trip`.
                // Exit navigation cleanly so no dead `nav.*` calls remain, and surface the honest refusal in Preview.
                val finalHere = liveHere ?: state.value.here
                liveWalk = null
                liveProgress = null
                liveNav = null
                liveHere = null
                followedLevel = null
                hudPublishAccumS = 0.0
                navTickAccumS = 0.0
                returnToResults = null
                returnToMySpots = false
                previewMoved = false
                clearRoute()
                val nextPhase: Phase = if (phase.destination.isSamePlaceAs(RouteEndpoint.CurrentLocation)) {
                    Phase.Browse
                } else {
                    Phase.Preview(
                        origin = RouteEndpoint.CurrentLocation,
                        destination = phase.destination,
                        profile = phase.profile,
                        preferIndoor = phase.preferIndoor,
                        options = mapOf(phase.profile to plan),
                    )
                }
                _state.update { curState ->
                    curState.copy(here = finalHere ?: curState.here, phase = nextPhase)
                }
                showStationPlan()
                syncMarkers()
                syncResultSet()
                toast(if (plan.outcome == "step_free_blocked_by_outage") Str.stepFreeBlockedNav else Str.noRouteGeneric)
            }
            plan.isRoute && plan.guidance != null -> {
                val refreshedNav = navCall("nav.state", buildJsonObject { })?.nav
                applyNavReplanResponse(
                    NavResponse(nav = refreshedNav, outcome = plan.outcome, guidance = plan.guidance),
                    newPlan = plan,
                )
                followedLevel = null
                follow()
            }
        }
    }

    /** Peeks a floor leg from the compact trip strip during active navigation (enters `ManualPeek`). */
    fun peekRouteFloor(legIndex: Int, levelId: String) {
        if (state.value.phase !is Phase.Navigating) return
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = cur.copy(following = false, manualPeek = true))
        }
        mapCall("map.show_route_floor", buildJsonObject { put("leg_index", legIndex) })
        if (levelId.isNotBlank()) {
            mapCall("map.set_floor", buildJsonObject { put("level_id", levelId) })
        }
    }

    private fun applyNavReplanResponse(
        res: NavResponse,
        newProfile: RouteProfile? = null,
        newPreferIndoor: Boolean? = null,
        newPlan: RoutePlan? = null,
    ) {
        val currentPhase = state.value.phase as? Phase.Navigating ?: return
        val nextNav = res.nav
        if (nextNav != null) liveNav = nextNav
        val newGuidance = res.guidance
        val priorWalk = liveWalk ?: currentPhase.walk
        val updatedWalk = if (newGuidance != null) {
            DemoWalk(
                progressM = (nextNav?.progressM ?: 0.0).coerceIn(0.0, newGuidance.totalM),
                totalM = newGuidance.totalM,
                playing = priorWalk.playing,
                speed = priorWalk.speed,
            )
        } else {
            priorWalk
        }
        if (newGuidance != null) liveWalk = updatedWalk
        val replanOrigin = if (newGuidance != null) {
            resolveNavOrigin(RouteEndpoint.CurrentLocation, liveHere ?: state.value.here)
        } else {
            null
        }
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            val basePlan = newPlan ?: cur.plan
            val updatedPlan = if (newGuidance != null) basePlan.copy(guidance = newGuidance) else basePlan
            s.copy(
                preferIndoor = newPreferIndoor ?: s.preferIndoor,
                phase = cur.copy(
                    profile = newProfile ?: cur.profile,
                    preferIndoor = newPreferIndoor ?: cur.preferIndoor,
                    plan = updatedPlan,
                    walk = updatedWalk,
                    nav = nextNav ?: cur.nav,
                    resolvedOrigin = replanOrigin ?: cur.resolvedOrigin,
                    routeRevision = res.routeRevision?.takeIf { newGuidance != null } ?: cur.routeRevision,
                ),
            )
        }
        syncRouteRevision(res.routeRevision, guidance = null, progressM = nextNav?.progressM)
        refreshRouteWarnings(announceAdded = true)
        dispatchCues(nextNav)
    }

    /**
     * Follows core's report on an offline overlay it applied (`SideloadStore.acceptOverlayReporting`).
     * An overlay that cut the trip's route replaced it (a detour) or withdrew it (ADR-05: blocked),
     * and only this report carries the trip's `route_updated` or `step_free_blocked` cue about it:
     * the next fix or tick clears it. Call it on the UI thread, once the store has let go of its
     * lock, on the controller of the session the overlay went to.
     *
     * A report about a route the trip has since left is dropped, and an older trip state never
     * replaces a newer one. A cue already given (by its `cue_seq`) is not given again.
     */
    fun applyOverlayReport(raw: String) {
        val cur = state.value.phase as? Phase.Navigating ?: return
        val report = runCatching { decode<NavResponse>(raw) }.getOrNull() ?: return
        // Without a revision the overlay left the route alone: there is nothing to follow.
        val revision = report.routeRevision ?: return
        val shown = cur.routeRevision
        if (shown != null && revision < shown) return
        if (revision != shown) {
            // What was being said is about the route the overlay replaced.
            onCancelSpeech()
            syncRouteRevision(revision, report.guidance, progressM = report.nav?.progressM)
        }
        val shownNav = liveNav ?: cur.nav
        report.nav?.takeIf { shownNav == null || it.seq >= shownNav.seq }?.let { nextNav ->
            liveNav = nextNav
            _state.update { s ->
                val phase = s.phase as? Phase.Navigating ?: return@update s
                s.copy(phase = phase.copy(nav = nextNav))
            }
        }
        refreshRouteWarnings(announceAdded = true)
        dispatchCues(report.nav)
    }

    /**
     * Reads what the active route cannot vouch for (`route.warnings`) into the trip. With
     * [announceAdded], a screen reader hears each warning the trip did not show before.
     * The host calls it every [WARNINGS_REFRESH_INTERVAL_S] while a trip is open, so outage
     * data going stale shows up whether or not anything else changes.
     */
    fun refreshRouteWarnings(announceAdded: Boolean = true) {
        val cur = state.value.phase as? Phase.Navigating ?: return
        val next = try {
            decode<RouteWarnings>(session.call("route.warnings", buildJsonObject { put("now_unix_ms", now()) }.toString()))
        } catch (e: KnzException) {
            // The core has no route any more: nothing is left to warn about.
            if (e.code == "no_active_route") RouteWarnings() else return
        } catch (e: Exception) {
            return
        }
        if (next == cur.warnings) return
        _state.update { s ->
            val phase = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = phase.copy(warnings = next))
        }
        if (!announceAdded || !isScreenReaderActive()) return
        val lang = state.value.lang
        for (text in next.addedSince(cur.warnings).texts) {
            val spoken = text.get(lang)
            _state.update { it.copy(screenReaderCue = ScreenReaderCue(++announceSeq, spoken, AnnouncePriority.POLITE)) }
            onAnnounce(spoken, lang.code, AnnouncePriority.POLITE)
        }
    }

    /**
     * Keeps the plan's guidance on the route the core follows. Every reply that replaced the
     * route carries its `guidance`; one whose revision moved without it (an overlay refresh
     * read elsewhere) is caught up through `nav.guidance`.
     */
    private fun syncRouteRevision(revision: Long?, guidance: Guidance?, progressM: Double?) {
        val current = state.value.phase as? Phase.Navigating ?: return
        if (revision == null || current.routeRevision == revision) return
        if (guidance != null) {
            adoptGuidance(guidance, revision, progressM)
        } else {
            // A failed read leaves what is shown; a null answer means the core withdrew the route.
            val caughtUp = runCatching { decode<NavResponse>(mirrored("nav.guidance", null)) }.getOrNull() ?: return
            val replacement = caughtUp.guidance
            if (replacement == null) withdrawGuidance(revision) else adoptGuidance(replacement, revision, progressM)
        }
        // The warnings describe the route the core holds now: the replacement's, or none.
        refreshRouteWarnings(announceAdded = true)
    }

    /**
     * The core withdrew the route (ADR-05: the trip is `blocked`, no step-free way is left):
     * drop its steps, directions and walk, and silence what was being said about it. The trip,
     * its destination and the traveller's position stay for the route that replaces it.
     */
    private fun withdrawGuidance(revision: Long) {
        val current = state.value.phase as? Phase.Navigating ?: return
        // Stopped where it was, never "arrived": the walk belongs to the withdrawn route.
        val walk = (liveWalk ?: current.walk).copy(playing = false)
        liveWalk = walk
        liveProgress = null
        onCancelSpeech()
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = cur.copy(plan = cur.plan.copy(guidance = null), walk = walk, progress = null, routeRevision = revision, manualPeek = false))
        }
    }

    /**
     * Swaps the trip's guidance for [guidance]: map ribbon, banner steps, follow heading and the
     * "block this elevator" step all read the plan's guidance.
     */
    private fun adoptGuidance(guidance: Guidance, revision: Long?, progressM: Double?) {
        val current = state.value.phase as? Phase.Navigating ?: return
        val priorWalk = liveWalk ?: current.walk
        val walk = DemoWalk(
            progressM = (progressM ?: 0.0).coerceIn(0.0, guidance.totalM),
            totalM = guidance.totalM,
            playing = priorWalk.playing,
            speed = priorWalk.speed,
        )
        liveWalk = walk
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(phase = cur.copy(plan = cur.plan.copy(guidance = guidance), walk = walk, routeRevision = revision ?: cur.routeRevision))
        }
    }

    /**
     * `nav.start` replanned a preview that had gone stale (an outage, or other constraints) and
     * found no route: stay in the preview, say why, and show the refusal the planner gives now.
     */
    private fun refuseStaleStart(started: NavResponse?, preview: Phase.Preview) {
        liveWalk = null
        liveNav = null
        if (started?.outcome == "step_free_blocked_by_outage") {
            pulseStepFreeBlocked()
            toast(Str.stepFreeBlockedNav)
        }
        replanPreview(preview)
    }

    /** 全体 / 進行方向: the whole route, or back to following the traveller heading-up. */
    fun setFollowing(following: Boolean) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        _state.update { s ->
            val cur = s.phase as? Phase.Navigating ?: return@update s
            s.copy(
                phase = cur.copy(
                    following = following,
                    manualPeek = if (following) false else cur.manualPeek,
                    headingUp = following || cur.headingUp,
                ),
            )
        }
        if (following) {
            followedLevel = null
            follow()
        } else {
            mapCall("map.frame_route", null)
        }
    }

    /** The user moved the map by hand: a preview stops re-framing, navigation stops following, until asked again. */
    fun onUserGesture() {
        openingView = null
        if (state.value.phase is Phase.Preview) previewMoved = true
        val phase = state.value.phase as? Phase.Navigating ?: return
        if (phase.following) {
            _state.update { s ->
                val cur = s.phase as? Phase.Navigating ?: return@update s
                s.copy(phase = cur.copy(following = false))
            }
        }
    }

    fun endNav() {
        val navPhase = state.value.phase as? Phase.Navigating ?: return
        val wasArrived = navPhase.arrived || liveNav?.phase?.isArrived == true
        val finalHere = liveHere ?: state.value.here
        val arrivedTarget = if (wasArrived) arrivalTargetOf(navPhase, finalHere) else null
        val snapshot = if (!wasArrived) {
            EndedNavSnapshot(
                phase = navPhase,
                walk = liveWalk ?: navPhase.walk,
                here = finalHere,
                progress = liveProgress ?: navPhase.progress,
                nav = liveNav ?: navPhase.nav,
            )
        } else {
            null
        }
        teardownNavigation(finalHere)
        endedNavSnapshot = snapshot
        if (arrivedTarget != null) {
            exitToBrowseAtArrival(arrivedTarget.first, arrivedTarget.second, arrivedTarget.third)
        } else {
            showStationPlan()
            if (snapshot != null) {
                toast(
                    text = Str.routeEnded,
                    actionLabel = Str.undo,
                    action = ToastAction.UndoEndNav,
                    durationMs = UNDO_TOAST_DURATION_MS,
                )
            }
        }
        syncMarkers()
        syncResultSet()
        maybeRecordEngineSnapshot(force = true)
    }

    private fun resolveNavOrigin(origin: RouteEndpoint, here: Estimate?): RouteEndpoint {
        if (origin !is RouteEndpoint.CurrentLocation) return origin
        val levelId = here?.levelId
        val xyz = here?.xyz
        return if (levelId != null && xyz != null && xyz.size >= 2) {
            RouteEndpoint.Picked(
                PickedPoint(
                    x = xyz[0],
                    y = xyz[1],
                    levelId = levelId,
                    floorShortName = here.floorShortName,
                ),
            )
        } else {
            origin
        }
    }

    /** Restores the navigation session captured by the most recent mid-trip [endNav] (5 s Undo window). */
    fun undoEndNav() {
        val snap = endedNavSnapshot ?: return
        endedNavSnapshot = null
        resetGuidance()
        val s = state.value
        val replanOrigin = if (s.liveSensorsEnabled) {
            RouteEndpoint.CurrentLocation
        } else {
            snap.phase.resolvedOrigin
        }
        val replanned = plan(
            origin = replanOrigin,
            destination = snap.phase.destination,
            profile = snap.phase.profile,
            preferIndoor = snap.phase.preferIndoor,
            guidance = true,
        )
        val restoredGuidance = replanned?.takeIf { it.isRoute }?.guidance
        if (replanned == null || restoredGuidance == null) {
            // Re-plan failed (e.g. an asset outage now blocks the route): abort Undo cleanly
            // instead of entering Phase.Navigating without an active Rust route.
            toast(if (replanned?.outcome == "step_free_blocked_by_outage") Str.stepFreeBlockedNav else Str.noRouteGeneric)
            return
        }

        clearSelection()
        val restoredTotalM = restoredGuidance.totalM
        // Progress marks a spot only along the route it was measured on: a different way there is walked from its start.
        val mustRebase = s.liveSensorsEnabled || restoredGuidance.points != snap.phase.plan.guidance?.points
        val restoredWalk = if (mustRebase) {
            DemoWalk(
                progressM = 0.0,
                totalM = restoredTotalM,
                playing = if (s.liveSensorsEnabled) false else snap.walk.playing,
                speed = s.walkSpeed,
            )
        } else {
            DemoWalk(
                progressM = snap.walk.progressM.coerceIn(0.0, restoredTotalM),
                totalM = restoredTotalM,
                playing = snap.walk.playing,
                speed = s.walkSpeed,
            )
        }
        val restoredProgress = if (mustRebase) null else snap.progress

        followedLevel = null
        hudPublishAccumS = 0.0
        navTickAccumS = 0.0
        liveWalk = restoredWalk
        // Live mode routes from where the traveller is now; the ended trip's fix may be older, or the demo's.
        liveHere = if (s.liveSensorsEnabled) s.here else snap.here ?: s.here
        liveProgress = restoredProgress

        val started = navCall("nav.start", buildJsonObject {
            put("mode", "live")
            put("locale", s.lang.code)
            put("voice", effectiveVoiceMode())
            put("profile", snap.phase.profile.wire)
            put("prefer_indoor", snap.phase.preferIndoor)
            put("demo_speed", s.walkSpeed.toDouble())
            put("now_ms", timestamp())
        })
        if (started == null || started.refused) {
            // The core found no route to restore, or could not start it: nothing is left to undo to.
            liveWalk = null
            liveProgress = null
            liveNav = null
            liveHere = null
            clearRoute()
            syncMarkers()
            val blocked = started?.outcome == "step_free_blocked_by_outage"
            if (blocked) pulseStepFreeBlocked()
            toast(if (blocked) Str.stepFreeBlockedNav else Str.noRouteGeneric)
            return
        }
        liveNav = started.nav ?: if (mustRebase) null else snap.nav

        val restoredPhase = snap.phase.copy(
            plan = replanned,
            warnings = replanned.warnings,
            walk = restoredWalk,
            progress = restoredProgress,
            nav = liveNav,
            resolvedOrigin = if (mustRebase) resolveNavOrigin(replanOrigin, liveHere) else snap.phase.resolvedOrigin,
            // Without guidance the core started the route just planned: its revision is no news to catch up on.
            routeRevision = started.routeRevision?.takeIf { started.guidance == null } ?: snap.phase.routeRevision,
        )
        _state.update { it.copy(phase = restoredPhase, toast = null) }
        syncRouteRevision(started.routeRevision, started.guidance, progressM = started.nav?.progressM)
        refreshRouteWarnings(announceAdded = false)
        setMode(threeD = true)
        syncMarkers()
        syncResultSet()
        if (s.isDemo) scrub(restoredWalk.progressM, forcePublish = true)
        if (!restoredWalk.playing && s.isDemo && liveNav?.phase?.isArrived != true) {
            navCall("nav.pause", buildJsonObject { put("now_ms", timestamp()) })?.nav?.let { paused ->
                liveNav = paused
                _state.update { st ->
                    val cur = st.phase as? Phase.Navigating ?: return@update st
                    st.copy(phase = cur.copy(nav = paused))
                }
            }
        }
        syncSensorsForNavigation()
        if (restoredPhase.following) {
            follow()
        } else {
            mapCall("map.frame_route", null)
        }
    }

    /** Finishes an arrived trip and opens the destination POI's detail sheet without resetting camera mode/heading. */
    fun openArrivedDetails() {
        val navPhase = state.value.phase as? Phase.Navigating ?: return
        val poi = (navPhase.destination as? RouteEndpoint.Place)?.poi ?: return
        val finalHere = liveHere ?: state.value.here
        endedNavSnapshot = null
        teardownNavigation(finalHere)
        selectPoi(poi.poiId)
        syncMarkers()
        syncResultSet()
    }

    private fun teardownNavigation(finalHere: Estimate?) {
        stopLiveSensorsAndRecording()
        resetGuidance()
        if (liveNav != null) {
            navCall("nav.end", buildJsonObject { put("now_ms", timestamp()) })
        }
        liveWalk = null
        liveProgress = null
        liveNav = null
        hudPublishAccumS = 0.0
        navTickAccumS = 0.0
        returnToResults = null
        returnToMySpots = false
        clearRoute()
        _state.update { it.copy(here = finalHere ?: it.here, phase = Phase.Browse, fixSheetOpen = false, teleportArmed = false) }
        liveHere = null
    }

    private fun arrivalTargetOf(navPhase: Phase.Navigating, finalHere: Estimate?): Triple<String?, Double?, Double?> {
        val destPoint = navPhase.plan.guidance?.points?.lastOrNull()
        val destEndpointLevel = when (val d = navPhase.destination) {
            is RouteEndpoint.Place -> d.poi.levelId
            is RouteEndpoint.Picked -> d.point.levelId
            RouteEndpoint.CurrentLocation -> null
        }
        val destEndpointEast = when (val d = navPhase.destination) {
            is RouteEndpoint.Place -> d.poi.xyz.getOrNull(0)
            is RouteEndpoint.Picked -> d.point.x
            RouteEndpoint.CurrentLocation -> null
        }
        val destEndpointNorth = when (val d = navPhase.destination) {
            is RouteEndpoint.Place -> d.poi.xyz.getOrNull(1)
            is RouteEndpoint.Picked -> d.point.y
            RouteEndpoint.CurrentLocation -> null
        }
        val destStepLevel = navPhase.plan.guidance?.steps?.lastOrNull()?.levelId
        val levelId = navPhase.nav?.arrival?.level?.levelId?.takeIf { it.isNotBlank() }
            ?: finalHere?.levelId
            ?: destStepLevel
            ?: destEndpointLevel
        val east = finalHere?.xyz?.getOrNull(0) ?: destPoint?.xyz?.getOrNull(0) ?: destEndpointEast
        val north = finalHere?.xyz?.getOrNull(1) ?: destPoint?.xyz?.getOrNull(1) ?: destEndpointNorth
        return Triple(levelId, east, north)
    }

    /**
     * Smooth 800 ms exit-to-browse on arrival: preserves the destination floor,
     * current 2D/3D view mode, and current compass heading while easing out to a
     * comfortable browse span centered on the arrived location (instant snap under
     * reduced motion).
     */
    private fun exitToBrowseAtArrival(levelId: String?, east: Double?, north: Double?) {
        clearSelection()
        levelId?.let { level -> mapCall("map.set_floor", buildJsonObject { put("level_id", level) }) }
        mapCall("map.fly_to", buildJsonObject {
            east?.takeIf { it.isFinite() }?.let { put("east", it) }
            north?.takeIf { it.isFinite() }?.let { put("north", it) }
            put("span_m", ARRIVAL_EXIT_SPAN_M)
            put("duration_ms", ARRIVAL_EXIT_DURATION_MS)
        })
    }

    /**
     * The plain station view a route leaves behind: no selection, the traveller's storey, in plan, north up, framed whole.
     * The storey is the traveller's, not whichever one the map was left on: once the user takes the map
     * (a gesture, the floor rail, the overview) nothing follows the traveller across floors any more.
     */
    private fun showStationPlan() {
        // Nothing stays picked out: a trip's destination, or the place a preview was for.
        clearSelection()
        state.value.here?.levelId?.let { level -> mapCall("map.set_floor", buildJsonObject { put("level_id", level) }) }
        setMode(threeD = false)
        // set_mode is a no-op when the map is already in 2D, so undo heading-up and any tilt explicitly.
        mapCall("map.fly_to", buildJsonObject { put("azimuth_rad", 0.0); put("tilt_rad", 0.0) })
        mapCall("map.frame_station", buildJsonObject { })
    }

    /** Moves the demo traveller along the route: a made-up fix, so never in live mode. */
    private fun scrub(progressM: Double, forcePublish: Boolean) {
        if (!state.value.isDemo) return
        val result = try {
            decode<PositionResult>(mirrored("position.scrub", buildJsonObject {
                put("progress_m", progressM)
                put("timestamp_ms", timestamp())
            }))
        } catch (e: KnzException) {
            // The core withdrew the route in a reply this controller never read (a blocked trip):
            // catch up now, or a playing walk would keep scrubbing a route that is gone.
            if (e.code == "no_active_route") navHeartbeat()
            return
        } catch (e: Exception) {
            return
        }
        applyPositionResult(result, forcePublish, synthetic = true)
    }

    private fun applyPositionResult(result: PositionResult, forcePublish: Boolean, synthetic: Boolean = false) {
        val prevHere = liveHere ?: state.value.here
        val incoming = result.estimate
        if (incoming != null && prevHere != null && incoming.seq < prevHere.seq) {
            return
        }
        if (incoming != null) hereIsSynthetic = synthetic
        syncRouteRevision(result.routeRevision, result.guidance, progressM = result.nav?.progressM ?: result.routeProgress?.progressM)
        val prevProgress = liveProgress
        val prevNav = liveNav

        val nextHere = incoming ?: prevHere
        val nextProgress = result.routeProgress ?: prevProgress
        val nextNav = result.nav ?: prevNav

        liveHere = nextHere
        liveProgress = nextProgress
        liveNav = nextNav

        val floorChanged = nextHere?.levelId != prevHere?.levelId
        val stepChanged = nextProgress?.stepIndex != prevProgress?.stepIndex
        val navChanged = nextNav != null && navChangedSignificantly(prevNav, nextNav)
        val arrivedNow = nextNav?.phase?.isArrived == true && prevNav?.phase?.isArrived != true
        val relocatedNow = incoming?.relocated == true
        val honestyChanged = nextHere?.zoneAmbiguous != prevHere?.zoneAmbiguous ||
            nextHere?.suggestedLevelId != prevHere?.suggestedLevelId ||
            nextHere?.floorLocked != prevHere?.floorLocked

        if (arrivedNow) {
            liveWalk = liveWalk?.copy(playing = false)
        }

        if (forcePublish || floorChanged || stepChanged || navChanged || arrivedNow || relocatedNow || honestyChanged) {
            hudPublishAccumS = 0.0
            val walkSnapshot = liveWalk
            _state.update { s ->
                val phase = s.phase as? Phase.Navigating
                s.copy(
                    here = nextHere ?: s.here,
                    relocatedSeq = if (relocatedNow) s.relocatedSeq + 1 else s.relocatedSeq,
                    phase = phase?.copy(
                        walk = walkSnapshot ?: phase.walk,
                        progress = nextProgress ?: phase.progress,
                        nav = nextNav ?: phase.nav,
                    ) ?: s.phase,
                )
            }
        }
        dispatchCues(result.nav)
        follow()
        maybeRecordEngineSnapshot(force = false)
    }

    private fun effectiveVoiceMode(): String =
        CueDispatcher.resolveVoiceMode(state.value.voicePref, isHeadphonesConnected())

    private fun resetGuidance() {
        cueDispatcher.reset()
        onCancelSpeech()
        _state.update { if (it.screenReaderCue != null) it.copy(screenReaderCue = null) else it }
    }

    private fun pulseStepFreeBlocked() {
        if (state.value.hapticsEnabled) {
            onHaptic("step_free_blocked")
        }
    }

    private fun dispatchCues(nav: NavState?) {
        if (nav == null || nav.cues.isEmpty()) return
        val s = state.value
        val actions = cueDispatcher.dispatch(
            cues = nav.cues,
            progressM = nav.progressM,
            voicePref = s.voicePref,
            isHeadphones = isHeadphonesConnected(),
            prepareTick = s.prepareHaptics,
            screenReaderActive = isScreenReaderActive(),
        )
        for (action in actions) {
            if (action.haptic != null && s.hapticsEnabled) {
                onHaptic(action.haptic)
            }
            if (action.announce != null) {
                val cue = ScreenReaderCue(++announceSeq, action.text, action.announce)
                _state.update { it.copy(screenReaderCue = cue) }
                onAnnounce(action.text, action.lang, action.announce)
            } else if (action.speak) {
                onSpeak(action.text, action.lang)
            }
        }
    }

    /** Heading-up camera: centre on the traveller with the way ahead pointing up, on the traveller's storey. */
    private fun follow() {
        val s = state.value
        val phase = s.phase as? Phase.Navigating ?: return
        if (!phase.following || phase.manualPeek) return
        val guidance = phase.plan.guidance ?: return
        val here = liveHere ?: s.here
        val progress = liveProgress ?: phase.progress
        val walkProgressM = (liveWalk ?: phase.walk).progressM
        val at = progress?.matchedXyz?.takeIf { it.size >= 2 } ?: here?.xyz?.takeIf { it.size >= 2 } ?: return
        val effectiveProgressM = progress?.progressM ?: walkProgressM
        val liveSensorsDriving = s.liveSensorsEnabled && !(liveWalk ?: phase.walk).playing
        val heading = if (liveSensorsDriving) {
            here?.headingDeg ?: followHeadingDeg(guidance, effectiveProgressM)
        } else {
            followHeadingDeg(guidance, effectiveProgressM) ?: here?.headingDeg
        }
        here?.levelId?.takeIf { it != followedLevel }?.let { level ->
            mapCall("map.set_floor", buildJsonObject { put("level_id", level) })
            followedLevel = level
        }
        mapCall("map.fly_to", buildJsonObject {
            put("east", at[0])
            put("north", at[1])
            put("span_m", FOLLOW_SPAN_M)
            if (phase.headingUp) heading?.let { put("azimuth_rad", -Math.toRadians(it)) }
            put("follow", true)
        })
    }

    /**
     * Minimal polyline tangent for follow-camera azimuth before PR-G4 moves camera follow into Rust.
     * Degrees clockwise from north; null if the route has no horizontal span.
     */
    private fun followHeadingDeg(guidance: Guidance, progressM: Double): Double? {
        val points = guidance.points
        val cumulative = guidance.cumulativeM
        if (points.size < 2 || cumulative.size != points.size) return null
        var i = 0
        while (i < cumulative.size - 2 && cumulative[i + 1] <= progressM) i++
        while (i < points.size - 1) {
            val e0 = points[i].xyz.getOrElse(0) { 0.0 }
            val n0 = points[i].xyz.getOrElse(1) { 0.0 }
            val e1 = points[i + 1].xyz.getOrElse(0) { 0.0 }
            val n1 = points[i + 1].xyz.getOrElse(1) { 0.0 }
            if (hypot(e1 - e0, n1 - n0) >= 0.5) {
                val deg = Math.toDegrees(atan2(e1 - e0, n1 - n0))
                return if (deg < 0) deg + 360 else deg
            }
            i++
        }
        return null
    }

    private fun navChangedSignificantly(prev: NavState?, next: NavState): Boolean {
        if (prev == null) return true
        return prev.stepIndex != next.stepIndex ||
            prev.phase.kind != next.phase.kind ||
            prev.phase.stage != next.phase.stage ||
            prev.banner.primary.text != next.banner.primary.text ||
            prev.banner.countdownM != next.banner.countdownM ||
            prev.banner.tone != next.banner.tone ||
            prev.banner.glyph != next.banner.glyph ||
            prev.banner.anchorJa != next.banner.anchorJa ||
            prev.prompt?.kind != next.prompt?.kind ||
            prev.transition?.stage != next.transition?.stage ||
            prev.transition?.observedStop != next.transition?.observedStop
    }

    private fun navCall(method: String, payload: JsonObject?): NavResponse? =
        runCatching { decode<NavResponse>(mirrored(method, payload)) }.getOrNull()

    // ── Map controls ─────────────────────────────────────────────────────

    /**
     * The floor rail: shows storey [floor]; while navigating, the camera stops following. In a route
     * preview's plan, a storey the route is walked on pages to its leg.
     */
    fun setFloor(floor: Int) {
        onUserGesture()
        if (state.value.phase is Phase.Navigating) {
            _state.update { s ->
                val cur = s.phase as? Phase.Navigating ?: return@update s
                s.copy(phase = cur.copy(following = false, manualPeek = true))
            }
        }
        val preview = state.value.phase as? Phase.Preview
        if (preview != null && preview.floors.isNotEmpty()) {
            val leg = preview.floors.indexOfFirst { it.floorIndex == floor }
            if (leg >= 0) return showRouteLeg(leg)
            _state.update { it.copy(phase = preview.copy(leg = null)) }
        }
        mapCall("map.set_floor", buildJsonObject { put("floor", floor) })
        val results = state.value.phase as? Phase.Results
        if (results != null && results.filter.thisFloor) {
            state.value.station?.floors?.getOrNull(floor)?.canonicalLevelId?.let { levelId ->
                setResultFilter(results.filter, activeLevelId = levelId)
            }
        }
        syncMarkers()
    }

    /** Single floor / All floors in 3D (`map.set_cutaway_mode`); the spread request is kept across both. */
    fun setCutawayMode(mode: CutawayMode) {
        if (mode == state.value.cutawayMode) return
        _state.update { it.copy(cutawayMode = mode) }
        mapCall("map.set_cutaway_mode", buildJsonObject { put("mode", mode.wire) })
    }

    /** The "All floors" spread the user asked for; the map clamps what it draws to the stack's height. */
    fun setExplode(factor: Float) {
        val k = factor.coerceIn(1f, FloorRailModel.EXPLODE_MAX_SHORT)
        _state.update { it.copy(explode = k) }
        mapCall("map.set_explode", buildJsonObject { put("factor", k) })
    }

    /**
     * The 2D / 3D button. A route preview keeps its whole-trip overview in 3D; its plan starts on the
     * first leg and pages from storey to storey.
     */
    fun setMapMode(threeD: Boolean) {
        setMode(threeD)
        val preview = state.value.phase as? Phase.Preview
        if (preview?.selected?.isRoute == true && preview.floors.isNotEmpty()) {
            if (threeD) {
                _state.update { it.copy(phase = preview.copy(leg = null)) }
                previewMoved = false
                // Cut the building above the route's top storey, not at the leg the plan was paged to:
                // a lower cut would hide the legs walked above it.
                preview.floors.mapNotNull { it.floorIndex }.maxOrNull()?.let { top ->
                    mapCall("map.set_floor", buildJsonObject { put("floor", top) })
                }
                mapCall("map.frame_route", null)
            } else {
                return showRouteLeg(0)
            }
        }
        syncMarkers()
    }

    private fun setMode(threeD: Boolean) {
        this.threeD = threeD
        mapCall("map.set_mode", buildJsonObject { put("mode", if (threeD) "oblique_3d" else "plan_2d") })
    }

    // ── The demo traveller ───────────────────────────────────────────────

    fun armTeleport(armed: Boolean = true) = _state.update { it.copy(teleportArmed = armed) }

    fun resetHome() {
        val home = state.value.homePoiId ?: return
        if (seedDemoPosition(home)) toast(Str.startPointResetToast)
    }

    /** Puts the demo traveller at [poiId]: a made-up fix, never one live mode keeps. */
    private fun seedDemoPosition(poiId: String): Boolean {
        if (!state.value.isDemo) return false
        if (!pinAt(buildJsonObject { put("poi_id", poiId) })) return false
        hereIsSynthetic = true
        return true
    }

    /** Shows [poi] without claiming the traveller is there: its floor, centred. */
    private fun frameCamera(poi: Poi) {
        if (poi.levelId.isNotBlank()) mapCall("map.set_floor", buildJsonObject { put("level_id", poi.levelId) })
        if (poi.xyz.size >= 2) {
            mapCall("map.fly_to", buildJsonObject {
                put("east", poi.xyz[0])
                put("north", poi.xyz[1])
                put("span_m", 60.0)
            })
        }
    }

    /** Fixes the traveller at a location (`position.pin`), as the manual Tier 0 input does. */
    private fun pinAt(at: JsonObject): Boolean {
        val ts = timestamp()
        val payload = buildJsonObject {
            put("at", at)
            put("timestamp_ms", ts)
        }
        val result = runCatching {
            decode<PositionResult>(mirrored("position.pin", payload))
        }.getOrNull() ?: return false
        val estimate = result.estimate ?: return false
        recordFieldTraceUserFix("pin", payload)
        if (state.value.tripRecordingEnabled) {
            estimate.levelId?.let { tripRecorder?.recordPin(it, ts) }
        }
        if (state.value.phase is Phase.Navigating) {
            pauseLiveWalkForManualFix(result.routeProgress?.progressM)
            followedLevel = null
            applyPositionResult(result, forcePublish = true)
            maybeRecordEngineSnapshot(force = true)
            syncSensorsForNavigation()
        } else {
            hereIsSynthetic = false
            liveHere = estimate
            _state.update { s ->
                s.copy(
                    here = estimate,
                    relocatedSeq = if (estimate.relocated) s.relocatedSeq + 1 else s.relocatedSeq,
                )
            }
            maybeRecordEngineSnapshot(force = true)
            val preview = state.value.phase as? Phase.Preview
            if (preview != null && preview.needsOrigin) {
                replanPreview(preview)
            }
        }
        return true
    }

    fun consumeToast(id: Int) {
        val current = state.value.toast
        if (current?.id == id) {
            if (current.action == ToastAction.UndoEndNav) {
                endedNavSnapshot = null
            }
            _state.update { if (it.toast?.id == id) it.copy(toast = null) else it }
        }
    }

    private fun toast(
        text: L10n,
        actionLabel: L10n? = null,
        action: ToastAction? = null,
        durationMs: Long = DEFAULT_TOAST_DURATION_MS,
    ) = _state.update { it.copy(toast = Toast(++toastId, text, actionLabel, action, durationMs)) }

    private fun clearSelection() {
        mapCall("map.clear_selection", null)
    }

    private fun clearRoute() {
        runCatching { mirrored("route.clear", null) }
    }

    /** A session call whose effect the map shows (the route, the traveller's position). */
    private fun mirrored(method: String, payload: JsonObject?): String =
        session.call(method, payload?.toString() ?: "").also { requestRender() }

    /** Best-effort: returns null when there is no map or the call failed. */
    private fun mapCall(method: String, payload: JsonObject?): String? {
        if (method in CAMERA_METHODS) openingView = null
        val m = map ?: return null
        val raw = runCatching { m.call(method, payload?.toString() ?: "") }.getOrNull().also { requestRender() }
        if (raw != null && raw.contains("\"azimuth_rad\"")) {
            val az = runCatching { decode<MapViewState>(raw).azimuthRad }.getOrNull()
            if (az != null && az.isFinite()) {
                _state.update { it.copy(cameraAzimuthRad = wrapAngleRad(az)) }
            }
        }
        return raw
    }

    private inline fun <reified T> decode(json: String): T = KnzJson.decodeFromString(json)

    companion object {
        /** Map calls that move the camera or change the floor it shows: any of them replaces the opening view. */
        private val CAMERA_METHODS = setOf(
            "map.fly_to", "map.focus_poi", "map.frame_route", "map.frame_station",
            "map.reset_north", "map.set_floor", "map.set_mode", "map.show_route_floor",
        )
        /** Metres across the view's height while following: a few shopfronts either side. */
        const val FOLLOW_SPAN_M = 48.0
        /** Comfortable browse span (metres) eased to on arrival exit. */
        const val ARRIVAL_EXIT_SPAN_M = 64.0
        /** Smooth exit-to-browse camera ease duration (ms) when leaving an arrived trip. */
        const val ARRIVAL_EXIT_DURATION_MS = 800.0
        /** Minimum interval (seconds) between routine HUD/progress StateFlow publishes during 60 Hz Demo Walk. */
        const val HUD_PUBLISH_INTERVAL_S = 0.2
        /** Heartbeat interval (seconds) for time-driven `nav.tick` updates while stationary/paused. */
        const val NAV_TICK_INTERVAL_S = 0.25
        /** How often an open trip reads its route warnings again, so outage data going stale shows up. */
        const val WARNINGS_REFRESH_INTERVAL_S = 5.0
        /** Default 3D azimuth in `knz_scene::camera::AZIMUTH_3D`. */
        const val REST_AZIMUTH_3D = -0.42
        /** Minimum bearing offset (rad) before the Compass reset button appears. */
        const val COMPASS_THRESHOLD_RAD = 0.05
        /** Default status toast display duration (ms). */
        const val DEFAULT_TOAST_DURATION_MS = 2_200L
        /** Extended toast display duration (ms) for actionable Undo / Settings toasts. */
        const val UNDO_TOAST_DURATION_MS = 5_000L

        /** The ids of the shell's markers. */
        const val MARKER_DESIGNATED = 1
        const val MARKER_NEXT = 2
        const val MARKER_BACK = 3
        const val MARKER_SAVED_SPOT_BASE = 100

        fun wrapAngleRad(angle: Double): Double {
            var a = angle
            while (a > PI) a -= 2.0 * PI
            while (a < -PI) a += 2.0 * PI
            return a
        }

        fun isCompassVisible(azimuthRad: Double, is3D: Boolean): Boolean {
            if (!azimuthRad.isFinite()) return false
            val rest = if (is3D) REST_AZIMUTH_3D else 0.0
            return abs(wrapAngleRad(azimuthRad - rest)) > COMPASS_THRESHOLD_RAD
        }
    }
}
