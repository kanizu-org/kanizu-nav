package dev.kanizu.nav.state

import dev.kanizu.nav.core.CategoriesResult
import dev.kanizu.nav.core.CategoryChip
import dev.kanizu.nav.core.Estimate
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.LabelInfo
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.PickResult
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.PickHit
import dev.kanizu.nav.core.PositionResult
import dev.kanizu.nav.core.RouteFloor
import dev.kanizu.nav.core.RouteFloors
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.RouteProgress
import dev.kanizu.nav.core.SearchRecovery
import dev.kanizu.nav.core.SearchResult
import dev.kanizu.nav.i18n.Str
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.add
import kotlinx.serialization.json.addJsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import kotlin.math.hypot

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
            val floor = point.floorShortName?.takeIf { it.isNotBlank() }
                ?: floorName(point.levelId).takeIf { it.isNotBlank() && it != "—" }
            if (floor != null) "${Str.pickedPoint.get(lang)} · $floor" else Str.pickedPoint.get(lang)
        }
    }

    fun l10n(floorName: (String?) -> String = { "—" }): L10n = when (this) {
        CurrentLocation -> Str.here
        is Place -> poi.name
        is Picked -> L10n(label(Lang.Ja, floorName), label(Lang.En, floorName))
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
) {
    val isActive: Boolean get() = thisFloor || paid != PaidFilter.All || accessibleOnly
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
    ) : Phase {
        val sameEndpoints: Boolean get() = origin.isSamePlaceAs(destination)
        val selected: RoutePlan? get() = if (sameEndpoints) null else options[profile]
    }

    /** Choosing an origin or destination by positioning the map under a fixed centre pin. */
    data class PickOnMap(val slot: RouteEndpointSlot, val returnTo: Preview) : Phase

    data class Navigating(
        val destination: RouteEndpoint,
        val profile: RouteProfile,
        val plan: RoutePlan,
        val walk: DemoWalk,
        val progress: RouteProgress? = null,
        /** Heading-up camera on the traveller; false while the whole route is shown or the user moved the map. */
        val following: Boolean = true,
    ) : Phase {
        val arrived: Boolean get() = walk.arrived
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
    /** The POI the demo traveller starts from until moved. */
    val homePoiId: String? = null,
    val preferIndoor: Boolean = false,
    val autoWalk: Boolean = true,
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
) {
    val canUseCurrentLocation: Boolean get() = here != null || homePoiId != null
}

data class Toast(val id: Int, val text: L10n)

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
    private val now: () -> Long = System::currentTimeMillis,
) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    /** The map of this session, once it exists; calls on it are best-effort (a missing map draws nothing). */
    var map: JsonCaller? = null

    private var clock = 0L
    private var toastId = 0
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

    /** Timestamps for positioning inputs: the wall clock, but never going backwards. */
    private fun timestamp(): Long = maxOf(now(), clock + 1).also { clock = it }

    // ── Loading ──────────────────────────────────────────────────────────

    fun load(info: PackageInfo, pois: List<Poi>, lang: Lang) {
        val visible = pois.filter { !it.hidden }
        val home = visible.firstOrNull { it.category == "exit" } ?: visible.firstOrNull()
        val summary = runCatching { decode<CategoriesResult>(session.call("search.categories", "")) }.getOrNull()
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
            walkSpeed = state.value.walkSpeed,
            cutawayMode = state.value.cutawayMode,
            explode = state.value.explode,
        )
        // A new map opens on a single floor at the default spread: carry the user's choice over.
        if (state.value.cutawayMode != CutawayMode.SingleFloor) mapCall("map.set_cutaway_mode", buildJsonObject { put("mode", state.value.cutawayMode.wire) })
        if (state.value.explode != FloorRailModel.DEFAULT_EXPLODE) mapCall("map.set_explode", buildJsonObject { put("factor", state.value.explode) })
        threeD = false
        sentMarkers = emptyList()
        sentResultSet = emptyList()
        returnToResults = null
        home?.let { pinAt(buildJsonObject { put("poi_id", it.poiId) }) }
    }

    fun setLang(lang: Lang) = _state.update { it.copy(lang = lang) }

    // ── Browse, search, detail ───────────────────────────────────────────

    /** Leaving a route preview for search drops the previewed route, as the web app does, and the preview's 3D overview with it. */
    fun openSearch() {
        if (state.value.phase is Phase.Preview) {
            clearRoute()
            showStationPlan()
        }
        if (state.value.phase is Phase.Detail) clearSelection()
        returnToResults = null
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
        if (!s.canUseCurrentLocation) return
        putJsonObject("rank_by_walking") {
            putJsonObject("from") { endpoint(RouteEndpoint.CurrentLocation, s) }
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
            put("locale", s.lang.code)
            put("limit", 200)
            walkingRank(s)
            categoryId?.let { put("category", it) }
            query?.takeIf { it.isNotBlank() }?.let { put("text", it) }
            activeLevelId?.takeIf { it.isNotBlank() }?.let { put("level_id", it) }
            if (s.hasZones && filter.paid != PaidFilter.All) put("paid", filter.paid.wire)
            if (filter.accessibleOnly) put("accessible_only", true)
        }
        val found = runCatching { decode<SearchResult>(session.call("search.query", payload.toString())) }.getOrNull()
        return Found(found?.hits?.filter { !it.hidden }.orEmpty(), found?.recovery)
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
                put("locale", s.lang.code)
                put("limit", 40)
                walkingRank(s)
            }
            runCatching { decode<SearchResult>(session.call("search.query", payload.toString())).hits.filter { !it.hidden } }.getOrDefault(emptyList())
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
        (s.phase as? Phase.Results)?.let { returnToResults = it }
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
        val floorShort = s.station?.levels?.firstOrNull { it.levelId == levelId }?.shortName?.takeIf { it.isNotBlank() }
            ?: s.station?.floors?.getOrNull(hit.floor)?.shortName?.takeIf { it.isNotBlank() }
        return PickedPoint(hit.enu[0], hit.enu[1], levelId, floorShort)
    }

    /**
     * A tap on the map, in points. A place's label or room opens the place; an empty stretch of
     * floor drops a pin there and opens the selected point (指定した場所); off the station, nothing.
     */
    fun onMapTap(xPt: Float, yPt: Float) {
        val s = state.value
        if (s.phase is Phase.Navigating || s.phase is Phase.Preview || s.phase is Phase.PickOnMap ||
            (s.phase as? Phase.Search)?.purpose is SearchPurpose.PickEndpoint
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
                (s.phase as? Phase.Results)?.let { returnToResults = it }
                Phase.Detail(poi)
            }
            spot != null -> {
                // A bare spot is no room: the unit the pick highlighted under it is not what was chosen.
                returnToResults = null
                clearSelection()
                Phase.Designated(spot)
            }
            s.phase is Phase.Results -> s.phase
            s.phase is Phase.Detail && returnToResults != null -> {
                clearSelection()
                returnToResults!!.also { returnToResults = null }
            }
            else -> {
                returnToResults = null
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
                _state.update { it.copy(phase = Phase.Browse) }
            }
            is Phase.Detail -> {
                // The place is closed: its label and its room are no longer picked out.
                clearSelection()
                val saved = returnToResults
                if (saved != null) {
                    returnToResults = null
                    _state.update { it.copy(phase = saved) }
                } else {
                    _state.update { it.copy(phase = Phase.Browse) }
                }
            }
            // The pin goes with its sheet (syncMarkers below).
            is Phase.Designated -> {
                returnToResults = null
                _state.update { it.copy(phase = Phase.Browse) }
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
            is Phase.Navigating -> endNav()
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
        if (preview.sameEndpoints) {
            clearRoute()
            _state.update { it.copy(phase = preview.copy(options = emptyMap(), floors = emptyList(), leg = null)) }
            syncMarkers()
            syncResultSet()
            return
        }
        // All profiles as previews (no guidance) for the profile switcher, then the chosen one as the active route.
        val options = RouteProfile.entries
            .associateWith { plan(preview.origin, preview.destination, it, preview.preferIndoor, guidance = false) }
            .filterValues { it != null }
            .mapValues { it.value!! }
        _state.update { it.copy(phase = preview.copy(options = options)) }
        showProfile(preview.profile)
        syncResultSet()
    }

    private fun showProfile(profile: RouteProfile) {
        val phase = state.value.phase as? Phase.Preview ?: return
        if (phase.sameEndpoints) return
        // A refused step-free request ends the active route: the map shows no ribbon, never a stepped one.
        val active = plan(phase.origin, phase.destination, profile, phase.preferIndoor, guidance = true)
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

    /** A tap on a marker the shell drew: a floor-change bubble pages the route to the storey it names. */
    fun onMarkerTap(id: Int) {
        val preview = state.value.phase as? Phase.Preview ?: return
        val leg = preview.leg ?: return
        when (id) {
            MARKER_NEXT -> showRouteLeg(leg + 1)
            MARKER_BACK -> showRouteLeg(leg - 1)
        }
    }

    /** The markers the phase calls for: the selected point's pin, or the landings of the route leg in view. */
    private fun wantedMarkers(): List<MapMarker> = when (val phase = state.value.phase) {
        is Phase.Designated -> listOf(MapMarker(MARKER_DESIGNATED, MarkerKind.DesignatedPoint, phase.point.levelId, phase.point.x, phase.point.y))
        is Phase.Preview -> {
            val floor = phase.leg?.takeIf { !threeD }?.let { phase.floors.getOrNull(it) }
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
        val payload = buildJsonObject {
            putJsonObject("from") { endpoint(origin, s) }
            putJsonObject("to") { endpoint(destination, s) }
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

    private fun JsonObjectBuilder.endpoint(endpoint: RouteEndpoint, s: UiState) {
        when (endpoint) {
            RouteEndpoint.CurrentLocation -> {
                val here = s.here
                val xyz = here?.xyz
                if (here != null && xyz != null && xyz.size >= 2 && here.levelId != null) {
                    put("x", xyz[0])
                    put("y", xyz[1])
                    put("level_id", here.levelId)
                } else {
                    put("poi_id", s.homePoiId ?: "")
                }
            }
            is RouteEndpoint.Place -> put("poi_id", endpoint.poi.poiId)
            is RouteEndpoint.Picked -> {
                put("x", endpoint.point.x)
                put("y", endpoint.point.y)
                put("level_id", endpoint.point.levelId)
            }
        }
    }

    // ── Navigation ───────────────────────────────────────────────────────

    fun startNav() {
        val s = state.value
        val phase = s.phase as? Phase.Preview ?: return
        if (phase.sameEndpoints) return
        val plan = phase.selected?.takeIf { it.isRoute && it.guidance != null } ?: return
        val walk = DemoWalk(totalM = plan.guidance!!.totalM, playing = s.autoWalk, speed = s.walkSpeed)
        followedLevel = null
        _state.update { it.copy(phase = Phase.Navigating(phase.destination, phase.profile, plan, walk)) }
        setMode(threeD = true)
        syncMarkers()
        scrub(0.0)
    }

    /** Advances the demo walk by `dtS` seconds of wall time. */
    fun tick(dtS: Double) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        val walk = phase.walk.advance(dtS)
        if (walk == phase.walk) return
        _state.update { it.copy(phase = phase.copy(walk = walk)) }
        scrub(walk.progressM)
    }

    /** Plays or pauses the walk; playing after arrival walks the route again from the start. */
    fun setPlaying(playing: Boolean) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        val replay = playing && phase.walk.arrived
        val walk = if (replay) phase.walk.copy(progressM = 0.0, playing = true) else phase.walk.copy(playing = playing)
        _state.update { it.copy(phase = phase.copy(walk = walk, following = phase.following || replay)) }
        if (replay) {
            // The map may have been left on another storey since arrival: follow from scratch.
            followedLevel = null
            scrub(0.0)
        }
    }

    fun setSpeed(speed: Float) {
        _state.update { it.copy(walkSpeed = speed.coerceIn(DemoWalk.MIN_SPEED, DemoWalk.MAX_SPEED)) }
        updateWalk { it.withSpeed(speed) }
    }

    fun setAutoWalk(auto: Boolean) = _state.update { it.copy(autoWalk = auto) }

    private fun updateWalk(change: (DemoWalk) -> DemoWalk) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        _state.update { it.copy(phase = phase.copy(walk = change(phase.walk))) }
    }

    /** 全体 / 進行方向: the whole route, or back to following the traveller heading-up. */
    fun setFollowing(following: Boolean) {
        val phase = state.value.phase as? Phase.Navigating ?: return
        _state.update { it.copy(phase = phase.copy(following = following)) }
        if (following) {
            followedLevel = null
            follow()
        } else {
            mapCall("map.frame_route", null)
        }
    }

    /** The user moved the map by hand: a preview stops re-framing, navigation stops following, until asked again. */
    fun onUserGesture() {
        if (state.value.phase is Phase.Preview) previewMoved = true
        val phase = state.value.phase as? Phase.Navigating ?: return
        if (phase.following) _state.update { it.copy(phase = phase.copy(following = false)) }
    }

    fun endNav() {
        if (state.value.phase !is Phase.Navigating) return
        returnToResults = null
        clearRoute()
        showStationPlan()
        _state.update { it.copy(phase = Phase.Browse) }
        syncMarkers()
        syncResultSet()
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

    private fun scrub(progressM: Double) {
        val result = runCatching {
            decode<PositionResult>(mirrored("position.scrub", buildJsonObject {
                put("progress_m", progressM)
                put("timestamp_ms", timestamp())
            }))
        }.getOrNull() ?: return
        _state.update { s ->
            val phase = s.phase as? Phase.Navigating
            s.copy(here = result.estimate ?: s.here, phase = phase?.copy(progress = result.routeProgress ?: phase.progress) ?: s.phase)
        }
        follow()
    }

    /** Heading-up camera: centre on the traveller with the way ahead pointing up, on the traveller's storey. */
    private fun follow() {
        val s = state.value
        val phase = s.phase as? Phase.Navigating ?: return
        if (!phase.following) return
        val guidance = phase.plan.guidance ?: return
        val at = phase.progress?.matchedXyz?.takeIf { it.size >= 2 } ?: s.here?.xyz?.takeIf { it.size >= 2 } ?: return
        val heading = RouteGeometry.headingDegAt(guidance, phase.walk.progressM)
        s.here?.levelId?.takeIf { it != followedLevel }?.let { level ->
            mapCall("map.set_floor", buildJsonObject { put("level_id", level) })
            followedLevel = level
        }
        mapCall("map.fly_to", buildJsonObject {
            put("east", at[0])
            put("north", at[1])
            put("span_m", FOLLOW_SPAN_M)
            heading?.let { put("azimuth_rad", -Math.toRadians(it)) }
            put("follow", true)
        })
    }

    // ── Map controls ─────────────────────────────────────────────────────

    /**
     * The floor rail: shows storey [floor]; while navigating, the camera stops following. In a route
     * preview's plan, a storey the route is walked on pages to its leg.
     */
    fun setFloor(floor: Int) {
        onUserGesture()
        val preview = state.value.phase as? Phase.Preview
        if (preview != null && !threeD && preview.floors.isNotEmpty()) {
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

    /**
     * The 2D / 3D button. A route preview keeps its whole-trip overview in 3D; its plan starts on the
     * first leg and pages from storey to storey.
     */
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
        if (pinAt(buildJsonObject { put("poi_id", home) })) toast(Str.startPointResetToast)
    }

    /** Fixes the traveller at a location (`position.pin`), as the manual Tier 0 input does. */
    private fun pinAt(at: JsonObject): Boolean {
        val result = runCatching {
            decode<PositionResult>(mirrored("position.pin", buildJsonObject {
                put("at", at)
                put("timestamp_ms", timestamp())
            }))
        }.getOrNull() ?: return false
        _state.update { it.copy(here = result.estimate ?: it.here) }
        return result.estimate != null
    }

    fun startFromHere(poi: Poi) {
        if (pinAt(buildJsonObject { put("poi_id", poi.poiId) })) toast(Str.teleportedToast)
    }

    fun consumeToast(id: Int) = _state.update { if (it.toast?.id == id) it.copy(toast = null) else it }

    private fun toast(text: L10n) = _state.update { it.copy(toast = Toast(++toastId, text)) }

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
        val m = map ?: return null
        return runCatching { m.call(method, payload?.toString() ?: "") }.getOrNull().also { requestRender() }
    }

    private inline fun <reified T> decode(json: String): T = KnzJson.decodeFromString(json)

    companion object {
        /** Metres across the view's height while following: a few shopfronts either side. */
        const val FOLLOW_SPAN_M = 48.0

        /** The ids of the shell's markers. */
        const val MARKER_DESIGNATED = 1
        const val MARKER_NEXT = 2
        const val MARKER_BACK = 3
    }
}
