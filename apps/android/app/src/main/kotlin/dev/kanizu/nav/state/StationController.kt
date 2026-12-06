package dev.kanizu.nav.state

import dev.kanizu.nav.core.Estimate
import dev.kanizu.nav.core.JsonCaller
import dev.kanizu.nav.core.KnzJson
import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.core.PickResult
import dev.kanizu.nav.core.Poi
import dev.kanizu.nav.core.PositionResult
import dev.kanizu.nav.core.RoutePlan
import dev.kanizu.nav.core.RouteProgress
import dev.kanizu.nav.core.SearchResult
import dev.kanizu.nav.i18n.Str
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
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

sealed interface SearchPurpose {
    data object Browse : SearchPurpose
    data class PickEndpoint(val slot: RouteEndpointSlot, val returnTo: Phase.Preview) : SearchPurpose
}

/** Where the traveller is in the app's flow; each phase owns the bottom sheet. */
sealed interface Phase {
    data object Browse : Phase

    data class Search(
        val query: String,
        val results: List<Poi>,
        val purpose: SearchPurpose = SearchPurpose.Browse,
    ) : Phase

    data class Detail(val poi: Poi) : Phase

    /** All profiles planned as previews; [profile]'s is the session's active route, drawn on the map. */
    data class Preview(
        val origin: RouteEndpoint,
        val destination: RouteEndpoint,
        val profile: RouteProfile,
        val preferIndoor: Boolean = false,
        val options: Map<RouteProfile, RoutePlan> = emptyMap(),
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

    /** Timestamps for positioning inputs: the wall clock, but never going backwards. */
    private fun timestamp(): Long = maxOf(now(), clock + 1).also { clock = it }

    // ── Loading ──────────────────────────────────────────────────────────

    fun load(info: PackageInfo, pois: List<Poi>, lang: Lang) {
        val visible = pois.filter { !it.hidden }
        val home = visible.firstOrNull { it.category == "exit" } ?: visible.firstOrNull()
        _state.value = UiState(
            lang = lang,
            station = info,
            pois = visible,
            homePoiId = home?.poiId,
            preferIndoor = state.value.preferIndoor,
            autoWalk = state.value.autoWalk,
            walkSpeed = state.value.walkSpeed,
        )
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
        val s = state.value
        _state.update { it.copy(phase = Phase.Search("", s.pois.sortedBy { p -> p.name.get(s.lang) }, SearchPurpose.Browse)) }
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
    }

    fun setQuery(query: String) {
        val s = state.value
        val purpose = (s.phase as? Phase.Search)?.purpose ?: SearchPurpose.Browse
        val results = if (query.isBlank()) {
            s.pois.sortedBy { it.name.get(s.lang) }
        } else {
            val payload = buildJsonObject {
                put("text", query)
                put("locale", s.lang.code)
                put("limit", 40)
            }
            runCatching { decode<SearchResult>(session.call("search.query", payload.toString())).hits.filter { !it.hidden } }.getOrDefault(emptyList())
        }
        _state.update { it.copy(phase = Phase.Search(query, results, purpose)) }
    }

    fun selectPoi(poiId: String) {
        val s = state.value
        val poi = s.pois.firstOrNull { it.poiId == poiId } ?: return
        val pickPurpose = (s.phase as? Phase.Search)?.purpose as? SearchPurpose.PickEndpoint
        if (pickPurpose != null) {
            applyEndpoint(pickPurpose.returnTo, pickPurpose.slot, RouteEndpoint.Place(poi))
            return
        }
        mapCall("map.focus_poi", buildJsonObject {
            put("poi_id", poiId)
            put("select", true)
        })
        _state.update { it.copy(phase = Phase.Detail(poi)) }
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
            ?: run {
                if (hit.enu.size < 2) return@run null
                val levelId = hit.levelId ?: s.station?.floors?.getOrNull(hit.floor)?.canonicalLevelId ?: return@run null
                val floorShort = s.station?.levels?.firstOrNull { it.levelId == levelId }?.shortName?.takeIf { it.isNotBlank() }
                    ?: s.station?.floors?.getOrNull(hit.floor)?.shortName?.takeIf { it.isNotBlank() }
                RouteEndpoint.Picked(PickedPoint(hit.enu[0], hit.enu[1], levelId, floorShort))
            }
        if (endpoint == null) {
            toast(Str.pickOffMapToast)
            return
        }
        applyEndpoint(pickPhase.returnTo, pickPhase.slot, endpoint)
    }

    /** A tap on the map, in points. */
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
        _state.update { it.copy(phase = if (poi != null) Phase.Detail(poi) else Phase.Browse) }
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
            is Phase.Detail -> {
                // The place is closed: its label and its room are no longer picked out.
                clearSelection()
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
        if (preview.sameEndpoints) {
            clearRoute()
            _state.update { it.copy(phase = preview.copy(options = emptyMap())) }
            return
        }
        // All profiles as previews (no guidance) for the profile switcher, then the chosen one as the active route.
        val options = RouteProfile.entries
            .associateWith { plan(preview.origin, preview.destination, it, preview.preferIndoor, guidance = false) }
            .filterValues { it != null }
            .mapValues { it.value!! }
        _state.update { it.copy(phase = preview.copy(options = options)) }
        showProfile(preview.profile)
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
        if (active?.isRoute == true && active.guidance != null) {
            mapCall("map.set_mode", buildJsonObject { put("mode", "oblique_3d") })
            mapCall("map.frame_route", null)
        }
    }

    /**
     * The core does not re-frame when the viewport changes: a preview framed while the sheet was still
     * growing would leave the route's start under it. Frame the previewed route again for the new room,
     * unless the user has since moved the map: then the view they chose stays until the route changes.
     */
    fun onViewportChanged() {
        if (previewMoved) return
        if ((state.value.phase as? Phase.Preview)?.selected?.isRoute == true) mapCall("map.frame_route", null)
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
        mapCall("map.set_mode", buildJsonObject { put("mode", "oblique_3d") })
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
        clearRoute()
        showStationPlan()
        _state.update { it.copy(phase = Phase.Browse) }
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
        mapCall("map.set_mode", buildJsonObject { put("mode", "plan_2d") })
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

    /** The floor rail: shows storey [floor]; while navigating, the camera stops following. */
    fun setFloor(floor: Int) {
        onUserGesture()
        mapCall("map.set_floor", buildJsonObject { put("floor", floor) })
    }

    fun setMapMode(threeD: Boolean) {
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
    }
}
