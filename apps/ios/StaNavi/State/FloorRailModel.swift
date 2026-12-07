import Foundation

/// Which storeys 3D shows around the active one (`map.set_cutaway_mode`).
enum CutawayMode: String, Equatable {
    /// The active storey alone (with its same-ordinal siblings): the 3D default.
    case singleFloor = "single_floor"
    /// "All floors": the active storey over up to `FloorRailModel.stackWindow` − 1 below it, receding by rank.
    case stack
}

/// One storey on the rail: its map floor index and its ordinal (0 = ground, negative = below ground).
struct RailFloor: Equatable, Hashable {
    var index: Int
    var ordinal: Int
}

/// The window of floors the rail shows, as positions in the top-down list.
struct RailWindow: Equatable {
    var start: Int
    var end: Int
    var compact: Bool
}

enum RailEntry: Equatable, Hashable {
    /// A pill at this position in the top-down list.
    case floor(Int)
    /// A divider between two neighbours whose ordinals skip storeys (`28F ⋯ 7F`).
    case gap(above: Int, below: Int)
}

/// What lies past one end of the window: what that stepper carries as a badge.
struct OffWindow: Equatable {
    var route: Bool
    var count: Int
    var floors: Int
}

/// Scroll edge fades and off-viewport route/result cues for the scrollable floor rail.
struct RailScrollCues: Equatable {
    var canScrollUp: Bool
    var canScrollDown: Bool
    var routeAbove: Bool
    var routeBelow: Bool
    var countAbove: Int
    var countBelow: Int
}

enum FloorGroupKey: Hashable {
    case above, ground, below
}

/// One group of the All floors grid.
struct FloorGroupRow: Identifiable, Equatable {
    var key: FloorGroupKey
    var floors: [RailFloor]
    var id: FloorGroupKey { key }
}

/// The floor rail's arithmetic, one for one with `apps/web/src/state/floorRail.ts` and the
/// Android shell's `FloorRailModel.kt`.
///
/// - Up to `railScrollAbove` storeys the rail shows every floor at natural height.
/// - Above that it shows every floor in a bounded vertical scroll viewport (`railVisibleRows`
///   rows tall so a half-row peek signals scrollability) with top/bottom edge fades, off-screen
///   route/result cues, and a pinned button to every floor in a grouped grid.
/// - "All floors" (`stack`) stacks the active storey over up to `stackWindow` − 1 below it, and
///   the spread it may open to narrows as the stack grows (`explodeMax`).
enum FloorRailModel {
    static let railCompactAbove = 7
    static let railWindowSize = 5
    static let railScrollAbove = 6
    static let railVisibleRows: Double = 5.5
    static let stackWindow = 5
    static let defaultExplode = 1.4
    static let explodeMaxShort = 2.2
    static let explodeMaxTall = 1.15

    /// The package's floors, top storey first, each with the ordinal of its highest member level.
    static func railFloors(_ info: PackageInfo) -> [RailFloor] {
        var ordinals: [Int: Int] = [:]
        for level in info.levels {
            guard let floor = level.floor else { continue }
            ordinals[floor] = max(ordinals[floor] ?? Int.min, level.ordinal)
        }
        let order = info.floors.indices.sorted { a, b in
            let za = info.floors[a].zM, zb = info.floors[b].zM
            if za != zb { return za > zb }
            return (ordinals[a] ?? 0) > (ordinals[b] ?? 0)
        }
        return order.map { RailFloor(index: $0, ordinal: ordinals[$0] ?? 0) }
    }

    /// The widest spread `storeys` stacked storeys allow: `knz_scene::scene::explode_max`.
    static func explodeMax(_ storeys: Int) -> Double {
        let t = Double(max(0, storeys - 1)) / Double(stackWindow - 1)
        return min(explodeMaxShort, max(explodeMaxTall, explodeMaxShort - (explodeMaxShort - explodeMaxTall) * t))
    }

    /// Distinct ordinals at or below the active floor's, capped at `stackWindow`.
    static func stackStoreys(_ floors: [RailFloor], activeIndex: Int) -> Int {
        guard let active = floors.first(where: { $0.index == activeIndex }) else { return 1 }
        let ordinals = Set(floors.filter { $0.ordinal <= active.ordinal }.map(\.ordinal))
        return min(stackWindow, max(1, ordinals.count))
    }

    /// The spread the map draws: 1 for a single floor, else the request within `explodeMax`.
    static func effectiveExplode(_ requested: Double, mode: CutawayMode, storeys: Int) -> Double {
        mode == .singleFloor ? 1 : min(max(1, requested), explodeMax(storeys))
    }

    /// The floor indices "All floors" stacks under the active one, the active one included.
    static func stackedFloors(_ floors: [RailFloor], activeIndex: Int) -> Set<Int> {
        guard let active = floors.first(where: { $0.index == activeIndex }) else { return [] }
        let keep = Set(Set(floors.map(\.ordinal).filter { $0 <= active.ordinal }).sorted(by: >).prefix(stackWindow))
        return Set(floors.filter { keep.contains($0.ordinal) }.map(\.index))
    }

    /// All floors up to `railCompactAbove`, else `size` pills centred on `activePosition` (moved `offset` by the steppers).
    static func railWindow(count: Int, activePosition: Int, offset: Int = 0, size: Int = railWindowSize) -> RailWindow {
        guard count > railCompactAbove else { return RailWindow(start: 0, end: count, compact: false) }
        let centre = max(0, activePosition) + offset
        let start = min(max(0, centre - size / 2), count - size)
        return RailWindow(start: start, end: start + size, compact: true)
    }

    /// How far the steppers can move a window centred on `activePosition`, as `min...max` offsets.
    static func offsetRange(count: Int, activePosition: Int, size: Int = railWindowSize) -> ClosedRange<Int> {
        guard count > railCompactAbove else { return 0...0 }
        let half = size / 2
        return (half - activePosition)...(count - size + half - activePosition)
    }

    /// The window's pills, top-down, with a gap divider where neighbouring ordinals skip storeys (compact rail only).
    static func railEntries(_ floors: [RailFloor], window: RailWindow) -> [RailEntry] {
        var out: [RailEntry] = []
        for i in window.start..<window.end {
            if window.compact, i > window.start, abs(floors[i - 1].ordinal - floors[i].ordinal) > 1 {
                out.append(.gap(above: i - 1, below: i))
            }
            out.append(.floor(i))
        }
        return out
    }

    /// What lies past either end of the window: the route, result counts, and how many floors.
    static func offWindow(_ floors: [RailFloor], window: RailWindow, routeFloors: Set<Int>, counts: [Int: Int]) -> (above: OffWindow, below: OffWindow) {
        func tally(_ part: ArraySlice<RailFloor>) -> OffWindow {
            OffWindow(
                route: part.contains { routeFloors.contains($0.index) },
                count: part.reduce(0) { $0 + (counts[$1.index] ?? 0) },
                floors: part.count
            )
        }
        return (tally(floors[0..<window.start]), tally(floors[window.end..<floors.count]))
    }

    /// Every floor, top-down, grouped for the All floors grid: above ground, ground, below ground.
    static func floorGroups(_ floors: [RailFloor]) -> [FloorGroupRow] {
        [
            FloorGroupRow(key: .above, floors: floors.filter { $0.ordinal > 0 }),
            FloorGroupRow(key: .ground, floors: floors.filter { $0.ordinal == 0 }),
            FloorGroupRow(key: .below, floors: floors.filter { $0.ordinal < 0 }),
        ].filter { !$0.floors.isEmpty }
    }

    /// True when the rail bounds its viewport and pins the All floors grid button.
    static func isScrollable(_ count: Int) -> Bool {
        count > railScrollAbove
    }

    /// Target scroll offset (pt) that centres `activePosition` inside `viewportHeight`.
    static func centeredScrollOffset(activePosition: Int, count: Int, rowHeight: Double, viewportHeight: Double) -> Double {
        guard count > 0, rowHeight > 0, viewportHeight > 0 else { return 0 }
        let pos = min(max(0, activePosition), count - 1)
        let maxScroll = max(0, Double(count) * rowHeight - viewportHeight)
        let itemCentre = (Double(pos) + 0.5) * rowHeight
        return min(max(0, itemCentre - viewportHeight * 0.5), maxScroll)
    }

    /// Edge-fade visibility and off-viewport route/result cues for the current scroll position.
    static func scrollCues(
        _ floors: [RailFloor],
        scrollOffset: Double,
        viewportHeight: Double,
        rowHeight: Double,
        routeFloors: Set<Int>,
        counts: [Int: Int]
    ) -> RailScrollCues {
        guard !floors.isEmpty, rowHeight > 0, viewportHeight > 0 else {
            return RailScrollCues(canScrollUp: false, canScrollDown: false, routeAbove: false, routeBelow: false, countAbove: 0, countBelow: 0)
        }
        let maxScroll = max(0, Double(floors.count) * rowHeight - viewportHeight)
        guard maxScroll > 1 else {
            return RailScrollCues(canScrollUp: false, canScrollDown: false, routeAbove: false, routeBelow: false, countAbove: 0, countBelow: 0)
        }
        let clamped = min(max(0, scrollOffset), maxScroll)
        let edgeEpsilon = 2.0
        let canScrollUp = clamped > edgeEpsilon
        let canScrollDown = clamped < maxScroll - edgeEpsilon
        let firstVisible = min(max(0, Int(floor((clamped + rowHeight * 0.25) / rowHeight))), floors.count)
        let lastVisibleExclusive = min(max(firstVisible, Int(ceil((clamped + viewportHeight - rowHeight * 0.25) / rowHeight))), floors.count)
        let above = canScrollUp ? floors[0..<firstVisible] : floors[0..<0]
        let below = canScrollDown ? floors[lastVisibleExclusive..<floors.count] : floors[0..<0]
        return RailScrollCues(
            canScrollUp: canScrollUp,
            canScrollDown: canScrollDown,
            routeAbove: above.contains { routeFloors.contains($0.index) },
            routeBelow: below.contains { routeFloors.contains($0.index) },
            countAbove: above.reduce(0) { $0 + (counts[$1.index] ?? 0) },
            countBelow: below.reduce(0) { $0 + (counts[$1.index] ?? 0) }
        )
    }

    /// Floor row index currently aligned with the top of the viewport, for haptic tick detents.
    static func scrollRowTick(scrollOffset: Double, rowHeight: Double, count: Int) -> Int {
        guard count > 0, rowHeight > 0 else { return 0 }
        let raw = Int(floor((max(0, scrollOffset) + rowHeight * 0.5) / rowHeight))
        return min(max(0, raw), count - 1)
    }
}
