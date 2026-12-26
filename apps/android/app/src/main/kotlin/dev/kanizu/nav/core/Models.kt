package dev.kanizu.nav.core

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** The JSON settings every knz result is read with: unknown fields are ignored, as the ABI may grow. */
val KnzJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
    coerceInputValues = true
}

/**
 * A localized string from a package or the UI copy. Package text from the Rust core and generated UI
 * copy carry all five UI languages (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`); package text may also
 * carry the `ja-Hira` reading and `_generic` / `_fallback` when `ja` is not the text on a physical sign.
 */
@Serializable
data class L10n(
    val ja: String = "",
    val en: String = "",
    @SerialName("zh-Hant") val zhHant: String? = null,
    @SerialName("zh-Hans") val zhHans: String? = null,
    val ko: String? = null,
    @SerialName("ja-Hira") val jaHira: String? = null,
    @SerialName("_generic") val generic: Boolean = false,
    @SerialName("_fallback") val fallback: List<String> = emptyList(),
) {
    /** The text for [lang]: its own, else English, else Japanese. */
    fun get(lang: Lang): String = when (lang) {
        Lang.Ja -> ja.ifBlank { en }
        Lang.En -> en.ifBlank { ja }
        Lang.ZhHant -> zhHant?.takeIf { it.isNotBlank() } ?: en.ifBlank { ja }
        Lang.ZhHans -> zhHans?.takeIf { it.isNotBlank() } ?: en.ifBlank { ja }
        Lang.Ko -> ko?.takeIf { it.isNotBlank() } ?: en.ifBlank { ja }
    }

    /**
     * The Japanese physical-signage second line: `ja` when the UI is not Japanese, the shown text differs
     * from it, and it is a real sign (not a generic label or another language standing in for it).
     */
    fun secondaryJa(lang: Lang): String? =
        ja.takeIf { lang != Lang.Ja && !generic && "ja" !in fallback && it.isNotBlank() && it != get(lang) }

    /** The line under the first: English under Japanese, the Japanese sign under any other language; null when it says the same thing. */
    fun other(lang: Lang): String? = if (lang == Lang.Ja) get(Lang.En).takeIf { it != get(lang) } else secondaryJa(lang)
}

/** A UI language by its BCP-47 tag. [ui] is the 2-language locale for Rust `nav.*` calls until PR-F7 lands. */
enum class Lang(val code: String, val autonym: String) {
    Ja("ja", "日本語"),
    En("en", "English"),
    ZhHant("zh-Hant", "繁體中文"),
    ZhHans("zh-Hans", "简体中文"),
    Ko("ko", "한국어");

    /** BCP-47 tag, as Rust and `LocaleList` take it. */
    val bcp47: String get() = code

    /** Chrome language: Japanese for [Ja], English otherwise. */
    val ui: Lang get() = if (this == Ja) Ja else En

    companion object {
        /**
         * A BCP-47 tag as the Rust core reads it: zh-TW/zh-HK/zh-MO are Traditional, any other zh Simplified,
         * empty is Japanese, a language the app does not ship English.
         */
        fun parse(tag: String?): Lang {
            val parts = tag.orEmpty().trim().lowercase().split('-', '_')
            return when (parts.first()) {
                "", "ja" -> Ja
                "ko" -> Ko
                "zh" -> if (parts.drop(1).any { it == "hant" || it == "tw" || it == "hk" || it == "mo" }) ZhHant else ZhHans
                else -> En
            }
        }

        /** The device language, read the same way. */
        fun of(locale: java.util.Locale): Lang =
            parse(listOf(locale.language, locale.script, locale.country).filter { it.isNotEmpty() }.joinToString("-"))
    }
}

@Serializable
data class Fence(
    @SerialName("package_generation") val packageGeneration: Long = 0,
    @SerialName("overlay_revision") val overlayRevision: Long = 0,
)

// ── Package ────────────────────────────────────────────────────────────────

@Serializable
data class PackageInfo(
    @SerialName("station_id") val stationId: String = "",
    val name: L10n = L10n(),
    val generation: Long = 0,
    @SerialName("schema_version") val schemaVersion: String = "",
    val levels: List<Level> = emptyList(),
    val floors: List<FloorGroup> = emptyList(),
)

@Serializable
data class Level(
    @SerialName("level_id") val levelId: String,
    val floor: Int? = null,
    val name: L10n = L10n(),
    @SerialName("short_name") val shortName: String = "",
    @SerialName("building_id") val buildingId: String? = null,
    val ordinal: Int = 0,
    @SerialName("z_m") val zM: Double = 0.0,
)

/** One drawn storey; several IMDF levels may share it. Its index in [PackageInfo.floors] is the map's floor index. */
@Serializable
data class FloorGroup(
    @SerialName("canonical_level_id") val canonicalLevelId: String,
    @SerialName("level_ids") val levelIds: List<String> = emptyList(),
    @SerialName("short_name") val shortName: String = "",
    @SerialName("z_m") val zM: Double = 0.0,
)

@Serializable
data class Poi(
    @SerialName("poi_id") val poiId: String,
    val name: L10n = L10n(),
    val category: String = "",
    @SerialName("stanavi_icon") val stanaviIcon: String? = null,
    @SerialName("level_id") val levelId: String = "",
    @SerialName("node_id") val nodeId: Long? = null,
    @SerialName("fare_zone_id") val fareZoneId: String? = null,
    val xyz: List<Double> = emptyList(),
    val accessible: Boolean = false,
    @SerialName("step_free_reachable") val stepFreeReachable: Boolean = false,
    val hidden: Boolean = false,
    /** Walking seconds and metres from the traveller, when the search ranked by walking (`rank_by_walking`). */
    @SerialName("walk_s") val walkS: Double? = null,
    @SerialName("walk_m") val walkM: Double? = null,
    /** `same_zone`, `via_gate` or `unreachable` relative to the traveller's fare zone. */
    @SerialName("zone_relation") val zoneRelation: String? = null,
    /** The lift, escalator or gate itself is out of service right now (ranked walking searches only). */
    @SerialName("out_of_service") val outOfService: Boolean = false,
    /** Coin-locker bays by size, counted from the package's `3d/instances.json`; null when none stand here. */
    @SerialName("locker_bays") val lockerBays: LockerBays? = null,
) {
    /** Whole minutes for a row, rounded the way the route preview rounds its ETA. */
    val walkMinutes: Int? get() = walkS?.let { maxOf(1, Math.round(it / 60.0).toInt()) }
    val isViaGate: Boolean get() = zoneRelation == "via_gate"

    companion object {
        /**
         * The #1 result earns the full-width card only when it was ranked by walking,
         * is on the traveller's side of the gates, and is in service.
         */
        fun heroOf(results: List<Poi>): Poi? = results.firstOrNull()?.takeIf { it.walkS != null && !it.isViaGate && !it.outOfService }
    }
}

/** Coin-locker bays by size: how many bays stand, not compartments, prices or availability. */
@Serializable
data class LockerBays(val small: Int = 0, val medium: Int = 0, val large: Int = 0) {
    val total: Int get() = small + medium + large
}

@Serializable
data class CategoryChip(
    val id: String,
    val label: L10n = L10n(),
    @SerialName("icon_id") val iconId: String = "poi_default_other",
    val count: Int = 0,
    @SerialName("is_quick") val isQuick: Boolean = false,
)

@Serializable
data class CategoriesResult(
    @SerialName("has_zones") val hasZones: Boolean = false,
    val chips: List<CategoryChip> = emptyList(),
    val categories: List<CategoryChip> = emptyList(),
)

@Serializable
data class SearchResult(val hits: List<Poi> = emptyList(), val recovery: SearchRecovery? = null)

/** Counterfactuals for an empty result set (ADR-05: never relaxes step-free or accessible filters). */
@Serializable
data class SearchRecovery(
    @SerialName("other_zone") val otherZone: OtherZone? = null,
    @SerialName("other_floors") val otherFloors: OtherFloors? = null,
) {
    @Serializable
    data class OtherZone(val paid: String = "free", val count: Int = 0)

    @Serializable
    data class OtherFloors(val count: Int = 0)
}

// ── Routing and guidance ───────────────────────────────────────────────────

@Serializable
data class RoutePlan(
    val outcome: String,
    @SerialName("distance_m") val distanceM: Double = 0.0,
    @SerialName("duration_s") val durationS: Double = 0.0,
    val profile: String = "",
    @SerialName("step_free") val stepFree: Boolean = false,
    @SerialName("stale_overlay_warning") val staleOverlayWarning: Boolean = false,
    /** A minimum width was asked for and some stretch of the route does not state its width. */
    @SerialName("width_unverified") val widthUnverified: Boolean = false,
    val guidance: Guidance? = null,
    val fence: Fence = Fence(),
) {
    val isRoute: Boolean get() = outcome == "route"
    val warnings: RouteWarnings get() = RouteWarnings(staleOverlayWarning, widthUnverified)
}

/**
 * What a route cannot vouch for: outage data that is not provably fresh, and a required
 * width some stretch does not state. Read from `route.warnings`, or taken from a plan.
 */
@Serializable
data class RouteWarnings(
    @SerialName("stale_overlay_warning") val staleOverlay: Boolean = false,
    @SerialName("width_unverified") val widthUnverified: Boolean = false,
) {
    val isEmpty: Boolean get() = !staleOverlay && !widthUnverified

    /** The warnings [this] raises that [previous] did not. */
    fun addedSince(previous: RouteWarnings): RouteWarnings =
        RouteWarnings(staleOverlay && !previous.staleOverlay, widthUnverified && !previous.widthUnverified)
}

@Serializable
data class RouteSummary(
    @SerialName("distance_m") val distanceM: Double = 0.0,
    @SerialName("duration_s") val durationS: Double = 0.0,
    @SerialName("level_ids") val levelIds: List<String> = emptyList(),
    val gates: Int = 0,
    @SerialName("outdoor_m") val outdoorM: Double = 0.0,
    @SerialName("step_free") val stepFree: Boolean = false,
)

@Serializable
data class Guidance(
    @SerialName("cumulative_m") val cumulativeM: List<Double> = emptyList(),
    val points: List<GuidePoint> = emptyList(),
    val steps: List<GuideStep> = emptyList(),
    val summary: RouteSummary? = null,
) {
    val totalM: Double get() = cumulativeM.lastOrNull() ?: 0.0
}

@Serializable
data class GuidePoint(val level: Int = 0, val xyz: List<Double> = emptyList())

@Serializable
data class GuideStep(
    val instruction: L10n = L10n(),
    val maneuver: String = "",
    @SerialName("distance_m") val distanceM: Double = 0.0,
    @SerialName("duration_s") val durationS: Double = 0.0,
    @SerialName("cumulative_m") val cumulativeM: Double = 0.0,
    @SerialName("level_id") val levelId: String? = null,
    @SerialName("asset_id") val assetId: String? = null,
    @SerialName("step_free") val stepFree: Boolean = true,
    @SerialName("landmark_poi_id") val landmarkPoiId: String? = null,
)

@Serializable
data class RouteProgress(
    @SerialName("progress_m") val progressM: Double = 0.0,
    @SerialName("remaining_m") val remainingM: Double = 0.0,
    @SerialName("remaining_s") val remainingS: Double = 0.0,
    @SerialName("step_index") val stepIndex: Int = 0,
    val state: String = "",
    @SerialName("matched_xyz") val matchedXyz: List<Double> = emptyList(),
)

// ── Positioning ────────────────────────────────────────────────────────────

@Serializable
data class VerticalView(
    val mode: String? = null,
)

@Serializable
data class BaroTelemetry(
    @SerialName("raw_hpa") val rawHpa: Double? = null,
    @SerialName("filtered_hpa") val filteredHpa: Double? = null,
    @SerialName("altitude_m") val altitudeM: Double? = null,
    val quarantined: Boolean = false,
    @SerialName("piston_spike_rejected") val pistonSpikeRejected: Boolean = false,
    @SerialName("transition_confirmed") val transitionConfirmed: Boolean = false,
    @SerialName("spikes_rejected_total") val spikesRejectedTotal: Int = 0,
)

@Serializable
data class RadioTelemetry(
    val source: String? = null,
    val verdict: String? = null,
    @SerialName("mahalanobis_d2") val mahalanobisD2: Double? = null,
)

@Serializable
data class Estimate(
    val xyz: List<Double> = emptyList(),
    @SerialName("level_id") val levelId: String? = null,
    @SerialName("floor_short_name") val floorShortName: String? = null,
    val seq: Long = 0,
    @SerialName("accuracy_m") val accuracyM: Double = 0.0,
    @SerialName("heading_deg") val headingDeg: Double? = null,
    val tier: String = "",
    @SerialName("node_id") val nodeId: Int? = null,
    @SerialName("edge_id") val edgeId: Int? = null,
    val hypotheses: Int? = null,
    @SerialName("floor_locked") val floorLocked: Boolean = true,
    @SerialName("floor_confidence") val floorConfidence: Double = 1.0,
    val relocated: Boolean = false,
    @SerialName("suggested_level_id") val suggestedLevelId: String? = null,
    @SerialName("zone_ambiguous") val zoneAmbiguous: Boolean = false,
    val vertical: VerticalView? = null,
    val baro: BaroTelemetry? = null,
    val radio: RadioTelemetry? = null,
)

@Serializable
data class MapViewState(
    @SerialName("azimuth_rad") val azimuthRad: Double? = null,
)

@Serializable
data class QuickPick(
    val kind: String = "gate",
    @SerialName("node_id") val nodeId: Long = 0,
    @SerialName("level_id") val levelId: String = "",
    @SerialName("poi_id") val poiId: String? = null,
    @SerialName("label_ja") val labelJa: String = "",
    @SerialName("label_en") val labelEn: String = "",
) {
    val id: String get() = poiId ?: "node-$nodeId"

    fun label(lang: Lang): String = when (lang) {
        Lang.Ja -> labelJa.ifBlank { labelEn }
        else -> labelEn.ifBlank { labelJa }
    }
}

@Serializable
data class QuickPicksResult(val picks: List<QuickPick> = emptyList())

@Serializable
data class AnchorResult(
    @SerialName("anchor_id") val anchorId: String? = null,
    val matched: String = "",
    @SerialName("node_id") val nodeId: Long? = null,
    @SerialName("level_id") val levelId: String = "",
    @SerialName("facing_deg") val facingDeg: Double? = null,
    val to: String? = null,
)

@Serializable
data class PositionResult(
    val estimate: Estimate? = null,
    @SerialName("route_progress") val routeProgress: RouteProgress? = null,
    val nav: NavState? = null,
    val anchor: AnchorResult? = null,
    val to: String? = null,
    /** The active route's revision while guidance is active; [guidance] comes with it when this fix replaced the route. */
    @SerialName("route_revision") val routeRevision: Long? = null,
    val guidance: Guidance? = null,
)

// ── Active Navigation (`nav.*`) ────────────────────────────────────────────

@Serializable
data class LevelRef(
    @SerialName("level_id") val levelId: String = "",
    @SerialName("short_name") val shortName: String = "",
)

@Serializable
data class RerouteOffer(
    @SerialName("delta_s") val deltaS: Double = 0.0,
    @SerialName("delta_m") val deltaM: Double = 0.0,
    @SerialName("new_duration_s") val newDurationS: Double = 0.0,
    @SerialName("new_distance_m") val newDistanceM: Double = 0.0,
    @SerialName("fare_gate_change") val fareGateChange: Boolean = false,
)

@Serializable
data class TripPhase(
    val kind: String = "guiding",
    val maneuver: Int = 0,
    val stage: String? = null,
    val transition: Int = 0,
    val offer: RerouteOffer? = null,
    val observed: LevelRef? = null,
    val expected: LevelRef? = null,
    val resume: String? = null,
) {
    val isGuiding: Boolean get() = kind == "guiding"
    val isTransition: Boolean get() = kind == "transition"
    val isOffRoute: Boolean get() = kind == "off_route"
    val isWrongFloor: Boolean get() = kind == "wrong_floor"
    val isArriving: Boolean get() = kind == "arriving"
    val isArrived: Boolean get() = kind == "arrived"
    val isPaused: Boolean get() = kind == "paused"
    val isEnded: Boolean get() = kind == "ended"
    /** The core withdrew the route (ADR-05): no step to follow until a new route replaces it. */
    val isBlocked: Boolean get() = kind == "blocked"
}

@Serializable
data class BannerText(
    val text: String = "",
    val lang: String = "ja",
)

@Serializable
data class NavLookahead(
    val glyph: String = "continue",
    val text: BannerText = BannerText(),
)

@Serializable
data class NavBannerState(
    val glyph: String = "continue",
    val chained: String? = null,
    @SerialName("countdown_m") val countdownM: Int? = null,
    val approximate: Boolean = false,
    val primary: BannerText = BannerText(),
    val lookahead: NavLookahead? = null,
    val tone: String = "route",
    val anchors: List<String?> = emptyList(),
    @SerialName("anchor_ja") val anchorJa: String? = null,
)

@Serializable
data class StripSegment(
    @SerialName("level_id") val levelId: String = "",
    @SerialName("short_name") val shortName: String = "",
    val share: Float = 1f,
    val connector: String? = null,
)

@Serializable
data class NavHudState(
    @SerialName("remaining_m") val remainingM: Double = 0.0,
    @SerialName("remaining_s") val remainingS: Double = 0.0,
    val progress: Float = 0f,
    @SerialName("floor_changes_left") val floorChangesLeft: Int = 0,
    val strip: List<StripSegment> = emptyList(),
    @SerialName("strip_at") val stripAt: Float = 0f,
)

@Serializable
data class DoorHint(
    val entry: String? = null,
    val exit: String? = null,
)

@Serializable
data class EscalatorBank(
    val index: Int = 0,
    val count: Int = 0,
)

@Serializable
data class TransitionState(
    @SerialName("transition_index") val transitionIndex: Int = 0,
    @SerialName("asset_id") val assetId: String? = null,
    @SerialName("edge_keys") val edgeKeys: List<String> = emptyList(),
    val kind: String = "other",
    val direction: String = "up",
    val from: LevelRef = LevelRef(),
    val to: LevelRef = LevelRef(),
    val stage: String = "approach",
    @SerialName("ride_fraction") val rideFraction: Float = 0f,
    @SerialName("flight_count") val flightCount: Int = 1,
    @SerialName("observed_stop") val observedStop: LevelRef? = null,
    @SerialName("exit_turn_deg") val exitTurnDeg: Float? = null,
    val door: DoorHint? = null,
    val stops: List<String> = emptyList(),
    val bank: EscalatorBank? = null,
    @SerialName("stand_side") val standSide: String? = null,
)

@Serializable
data class NavPrompt(
    val kind: String = "",
    @SerialName("delta_s") val deltaS: Double = 0.0,
    @SerialName("delta_m") val deltaM: Double = 0.0,
    @SerialName("new_duration_s") val newDurationS: Double = 0.0,
    @SerialName("new_distance_m") val newDistanceM: Double = 0.0,
    @SerialName("fare_gate_change") val fareGateChange: Boolean = false,
    val observed: LevelRef? = null,
    val expected: LevelRef? = null,
    @SerialName("waited_s") val waitedS: Int = 0,
)

@Serializable
data class NavArrival(
    val arrived: Boolean = false,
    val level: LevelRef = LevelRef(),
    @SerialName("distance_m") val distanceM: Double = 0.0,
    @SerialName("floor_changes") val floorChanges: Int = 0,
    val side: String? = null,
)

@Serializable
data class NavCue(
    @SerialName("cue_seq") val cueSeq: Long = 0,
    val kind: String = "",
    @SerialName("step_index") val stepIndex: Int? = null,
    val haptic: String? = null,
    val spoken: BannerText? = null,
    @SerialName("voice_level") val voiceLevel: String = "alerts",
    @SerialName("expires_at_m") val expiresAtM: Double? = null,
    @SerialName("timestamp_ms") val timestampMs: Long = 0,
)

@Serializable
data class NavState(
    val seq: Long = 0,
    val fence: Fence = Fence(),
    val mode: String = "live",
    val phase: TripPhase = TripPhase(),
    val confidence: String = "high",
    val banner: NavBannerState = NavBannerState(),
    val hud: NavHudState = NavHudState(),
    val transition: TransitionState? = null,
    val prompt: NavPrompt? = null,
    val arrival: NavArrival? = null,
    val cues: List<NavCue> = emptyList(),
    @SerialName("undo_end_until_ms") val undoEndUntilMs: Long? = null,
    @SerialName("step_index") val stepIndex: Int = 0,
    @SerialName("step_count") val stepCount: Int = 0,
    @SerialName("progress_m") val progressM: Double = 0.0,
    val locale: String = "ja",
    val voice: String = "mute",
)

@Serializable
data class NavResponse(
    val nav: NavState? = null,
    val outcome: String? = null,
    val guidance: Guidance? = null,
    /** Bumped by the core on every route replacement; the reply that made one carries [guidance]. */
    @SerialName("route_revision") val routeRevision: Long? = null,
) {
    /** `nav.start` found the preview stale and no route is left under the trip's constraints. */
    val refused: Boolean get() = outcome != null && outcome != "route"
}

// ── Map ────────────────────────────────────────────────────────────────────

@Serializable
data class MapView(
    @SerialName("active_floor") val activeFloor: Int = 0,
    @SerialName("level_id") val levelId: String? = null,
    val mode: String = "plan_2d",
)

@Serializable
data class PipStop(
    @SerialName("level_id") val levelId: String = "",
    @SerialName("short_name") val shortName: String = "",
    val ordinal: Int = 0,
    @SerialName("is_stop") val isStop: Boolean = true,
    @SerialName("door_bearing_deg") val doorBearingDeg: Float? = null,
)

@Serializable
data class PipResponse(
    val active: Boolean = false,
    val ready: Boolean = false,
    val kind: String? = null,
    @SerialName("from_level") val fromLevel: String? = null,
    @SerialName("to_level") val toLevel: String? = null,
    val stops: List<PipStop> = emptyList(),
    @SerialName("board_door_deg") val boardDoorDeg: Float? = null,
    @SerialName("exit_door_deg") val exitDoorDeg: Float? = null,
)

@Serializable
data class LabelInfo(
    @SerialName("label_id") val labelId: Int,
    val kind: String = "poi",
    val floor: Int = 0,
    @SerialName("level_id") val levelId: String? = null,
    val tier: Int = 2,
    val name: L10n? = null,
    @SerialName("poi_id") val poiId: String? = null,
    val category: String? = null,
    @SerialName("stanavi_icon") val stanaviIcon: String? = null,
    val logo: String? = null,
) {
    /** A building's name around the station: centred on its point, with no POI dot. */
    val isBuilding: Boolean get() = kind == "building"
}

@Serializable
data class LabelCatalog(
    @SerialName("package_generation") val packageGeneration: Long = 0L,
    val labels: List<LabelInfo> = emptyList(),
)

/** A building logo payload returned by `map.label_logo`. */
@Serializable
data class LabelLogo(
    val path: String = "",
    val mime: String = "",
    val base64: String = "",
)

@Serializable
data class LabelLogoReply(val logo: LabelLogo? = null)

@Serializable
data class PickResult(val hit: PickHit? = null)

@Serializable
data class PickHit(
    val floor: Int = 0,
    @SerialName("level_id") val levelId: String? = null,
    @SerialName("unit_id") val unitId: String? = null,
    @SerialName("poi_id") val poiId: String? = null,
    val enu: List<Double> = emptyList(),
)

/** `map.route_floors`: the levels the active route is walked on, in order. */
@Serializable
data class RouteFloors(val floors: List<RouteFloor> = emptyList())

@Serializable
data class RouteFloor(
    @SerialName("leg_index") val legIndex: Int = 0,
    @SerialName("level_id") val levelId: String = "",
    @SerialName("floor_index") val floorIndex: Int? = null,
    @SerialName("short_name") val shortName: String? = null,
    /** Where the leg leaves for the next one. */
    @SerialName("next_anchor") val nextAnchor: RouteAnchor? = null,
    /** Where the leg arrived from the previous one. */
    @SerialName("prev_anchor") val prevAnchor: RouteAnchor? = null,
)

/** A landing where a route changes level, on the leg's own level. */
@Serializable
data class RouteAnchor(
    @SerialName("east_m") val eastM: Double = 0.0,
    @SerialName("north_m") val northM: Double = 0.0,
    @SerialName("to_level_id") val toLevelId: String = "",
    @SerialName("to_floor_index") val toFloorIndex: Int? = null,
    val connector: String? = null,
)
