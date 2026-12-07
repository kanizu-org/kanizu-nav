package dev.kanizu.nav.state

import dev.kanizu.nav.core.PackageInfo

/** Which storeys 3D shows around the active one (`map.set_cutaway_mode`). */
enum class CutawayMode(val wire: String) {
    /** The active storey alone (with its same-ordinal siblings): the 3D default. */
    SingleFloor("single_floor"),

    /** "All floors": the active storey over up to [FloorRailModel.STACK_WINDOW] − 1 below it, receding by rank. */
    Stack("stack"),
}

/** One storey on the rail: its map floor index and its ordinal (0 = ground, negative = below ground). */
data class RailFloor(val index: Int, val ordinal: Int)

/** The window of floors the rail shows, as indices into the top-down list. */
data class RailWindow(val start: Int, val end: Int, val compact: Boolean)

sealed interface RailEntry {
    /** A pill: [position] indexes the top-down list. */
    data class Floor(val position: Int) : RailEntry

    /** A divider between two neighbours whose ordinals skip storeys (`28F ⋯ 7F`). */
    data class Gap(val above: Int, val below: Int) : RailEntry
}

/** What lies past one end of the window: what that stepper carries as a badge. */
data class OffWindow(val route: Boolean, val count: Int, val floors: Int)

enum class FloorGroupKey { Above, Ground, Below }

/**
 * The floor rail's arithmetic, one for one with `apps/web/src/state/floorRail.ts`
 * (and `FloorRailModel.swift`).
 *
 * - Up to [RAIL_COMPACT_ABOVE] storeys the rail shows every floor.
 * - Above that it shows [RAIL_WINDOW] whole pills around the active floor, with steppers that
 *   carry what lies past either end, a `⋯` divider where the window skips storeys, and one tap
 *   to every floor in a grouped grid.
 * - "All floors" (`stack`) stacks the active storey over up to [STACK_WINDOW] − 1 below it, and
 *   the spread it may open to narrows as the stack grows ([explodeMax]).
 */
object FloorRailModel {
    const val RAIL_COMPACT_ABOVE = 7
    const val RAIL_WINDOW = 5
    const val STACK_WINDOW = 5
    const val DEFAULT_EXPLODE = 1.4f
    const val EXPLODE_MAX_SHORT = 2.2f
    const val EXPLODE_MAX_TALL = 1.15f

    /** The package's floors, top storey first, each with the ordinal of its highest member level. */
    fun railFloors(info: PackageInfo): List<RailFloor> {
        val ordinals = HashMap<Int, Int>()
        for (level in info.levels) {
            val floor = level.floor ?: continue
            ordinals[floor] = maxOf(ordinals[floor] ?: Int.MIN_VALUE, level.ordinal)
        }
        return info.floors.indices
            .sortedWith(compareByDescending<Int> { info.floors[it].zM }.thenByDescending { ordinals[it] ?: 0 })
            .map { RailFloor(it, ordinals[it] ?: 0) }
    }

    /** The widest spread `storeys` stacked storeys allow: `knz_scene::scene::explode_max`. */
    fun explodeMax(storeys: Int): Float {
        val t = maxOf(0, storeys - 1).toFloat() / (STACK_WINDOW - 1)
        return (EXPLODE_MAX_SHORT - (EXPLODE_MAX_SHORT - EXPLODE_MAX_TALL) * t).coerceIn(EXPLODE_MAX_TALL, EXPLODE_MAX_SHORT)
    }

    /** Distinct ordinals at or below the active floor's, capped at [STACK_WINDOW]. */
    fun stackStoreys(floors: List<RailFloor>, activeIndex: Int): Int {
        val active = floors.firstOrNull { it.index == activeIndex } ?: return 1
        val ordinals = floors.filter { it.ordinal <= active.ordinal }.map { it.ordinal }.toSet()
        return ordinals.size.coerceIn(1, STACK_WINDOW)
    }

    /** The spread the map draws: 1 for a single floor, else the request within [explodeMax]. */
    fun effectiveExplode(requested: Float, mode: CutawayMode, storeys: Int): Float =
        if (mode == CutawayMode.SingleFloor) 1f else requested.coerceAtLeast(1f).coerceAtMost(explodeMax(storeys))

    /** The floor indices "All floors" stacks under the active one, the active one included. */
    fun stackedFloors(floors: List<RailFloor>, activeIndex: Int): Set<Int> {
        val active = floors.firstOrNull { it.index == activeIndex } ?: return emptySet()
        val keep = floors.map { it.ordinal }.filter { it <= active.ordinal }.distinct().sortedDescending().take(STACK_WINDOW).toSet()
        return floors.filter { it.ordinal in keep }.map { it.index }.toSet()
    }

    /** All floors up to [RAIL_COMPACT_ABOVE], else [size] pills centred on [activePosition] (moved [offset] by the steppers). */
    fun railWindow(count: Int, activePosition: Int, offset: Int = 0, size: Int = RAIL_WINDOW): RailWindow {
        if (count <= RAIL_COMPACT_ABOVE) return RailWindow(0, count, compact = false)
        val centre = maxOf(0, activePosition) + offset
        val start = (centre - size / 2).coerceAtLeast(0).coerceAtMost(count - size)
        return RailWindow(start, start + size, compact = true)
    }

    /** How far the steppers can move a window centred on [activePosition], as `min..max` offsets. */
    fun offsetRange(count: Int, activePosition: Int, size: Int = RAIL_WINDOW): IntRange {
        if (count <= RAIL_COMPACT_ABOVE) return 0..0
        val half = size / 2
        return (half - activePosition)..(count - size + half - activePosition)
    }

    /** The window's pills, top-down, with a gap divider where neighbouring ordinals skip storeys (compact rail only). */
    fun railEntries(floors: List<RailFloor>, window: RailWindow): List<RailEntry> = buildList {
        for (i in window.start until window.end) {
            if (window.compact && i > window.start && kotlin.math.abs(floors[i - 1].ordinal - floors[i].ordinal) > 1) add(RailEntry.Gap(i - 1, i))
            add(RailEntry.Floor(i))
        }
    }

    /** What lies past either end of the window: the route, result counts, and how many floors. */
    fun offWindow(floors: List<RailFloor>, window: RailWindow, routeFloors: Set<Int>, counts: Map<Int, Int>): Pair<OffWindow, OffWindow> {
        fun tally(part: List<RailFloor>) = OffWindow(part.any { it.index in routeFloors }, part.sumOf { counts[it.index] ?: 0 }, part.size)
        return tally(floors.subList(0, window.start)) to tally(floors.subList(window.end, floors.size))
    }

    /** Every floor, top-down, grouped for the All floors grid: above ground, ground, below ground. */
    fun floorGroups(floors: List<RailFloor>): List<Pair<FloorGroupKey, List<RailFloor>>> = listOf(
        FloorGroupKey.Above to floors.filter { it.ordinal > 0 },
        FloorGroupKey.Ground to floors.filter { it.ordinal == 0 },
        FloorGroupKey.Below to floors.filter { it.ordinal < 0 },
    ).filter { it.second.isNotEmpty() }
}
