import SwiftUI
import UIKit

/// The top of the screen: menu and search field, or menu and the step under way while navigating.
struct TopChrome: View {
    let state: UiState
    let onMenu: () -> Void
    let onSearch: () -> Void
    var loadHero: (String) async -> CGImage? = { _ in nil }

    var body: some View {
        let lang = state.lang
        HStack(alignment: .top, spacing: SnSpace.s2) {
            IconButton(systemName: "line.3.horizontal", label: Str.menu.get(lang), action: onMenu)
                .material(Circle())
                .accessibilityIdentifier("topbar.menu")
            if let navigation = state.phase.navigation {
                NavBanner(
                    navigation: navigation,
                    lang: lang,
                    placeContent: state.placeContent,
                    loadHero: loadHero
                )
            } else {
                SearchField(stationName: state.station?.name.get(lang) ?? "", lang: lang, action: onSearch)
            }
        }
    }
}

/// The search field over the map; it opens search in the sheet.
private struct SearchField: View {
    let stationName: String
    let lang: Lang
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            VStack(alignment: .leading, spacing: 0) {
                Label(Str.searchPlaceholder.get(lang), systemImage: "magnifyingglass")
                    .font(SnText.body)
                    .foregroundStyle(SnColor.ink2)
                    .lineLimit(1)
                if !stationName.isEmpty {
                    Text(stationName)
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.ink3)
                        .lineLimit(1)
                }
            }
            .frame(maxWidth: .infinity, minHeight: SnSpace.hit, alignment: .leading)
            .padding(.horizontal, SnSpace.s4)
            .padding(.vertical, 6)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .material(RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
        .accessibilityLabel(Str.searchPlaceholder.get(lang))
        .accessibilityValue(stationName)
        .accessibilityAddTraits(.isSearchField)
        .accessibilityIdentifier("topbar.search")
    }
}

/// The step under way, across the top of the map while navigating.
/// Renders Rust `NavState.banner` as single source of truth without `.updatesFrequently`
/// so VoiceOver does not chatter on every distance tick.
private struct NavBanner: View {
    let navigation: Navigation
    let lang: Lang
    var placeContent: PlaceContent = PlaceContent()
    var loadHero: (String) async -> CGImage? = { _ in nil }

    var body: some View {
        let nav = navigation.nav
        let banner = nav?.banner
        let steps = navigation.plan.guidance?.steps ?? []
        let currentStep: GuideStep? = {
            guard let idx = nav?.stepIndex, steps.indices.contains(idx) else { return nil }
            return steps[idx]
        }()
        let destPoiId: String? = {
            if case .place(let poi) = navigation.destination { return poi.poiId }
            return nil
        }()
        let thumbPoiId: String? = {
            if let first = banner?.anchors.compactMap({ $0 }).first(where: { !$0.isBlank }) { return first }
            if let stepPoi = currentStep?.landmarkPoiId, !stepPoi.isBlank { return stepPoi }
            if navigation.arrived || currentStep?.maneuver == "arrive" { return destPoiId }
            return nil
        }()
        let showBannerThumb: String? = {
            guard let poiId = thumbPoiId, StoreSections.of(placeContent[poiId]).hero else { return nil }
            return poiId
        }()
        let toneColor: Color = {
            if let tone = banner?.tone {
                switch tone {
                case "attention": return SnColor.warn
                case "success": return SnColor.ok
                default: return SnColor.route
                }
            }
            return navigation.arrived ? SnColor.ok : SnColor.route
        }()

        VStack(alignment: .leading, spacing: 0) {
            WithSidecarHero(
                photoKey: showBannerThumb.map { placeContent.heroKey($0) },
                load: {
                    guard let poiId = showBannerThumb else { return nil }
                    return await loadHero(poiId)
                }
            ) { bannerImage in
                HStack(alignment: .top, spacing: SnSpace.s3) {
                    if let banner {
                        VStack(spacing: 4) {
                            Image(systemName: navGlyphSystemName(banner.glyph))
                                .font(.title2.weight(.bold))
                                .frame(width: 32, height: 32)
                                .accessibilityHidden(true)
                            if let chained = banner.chained, !chained.isBlank {
                                Image(systemName: navGlyphSystemName(chained))
                                    .font(.caption.weight(.bold))
                                    .padding(4)
                                    .background(Color.white.opacity(0.22), in: Circle())
                                    .accessibilityHidden(true)
                            }
                        }
                        .padding(.top, 2)
                    }

                    VStack(alignment: .leading, spacing: 3) {
                        if let banner {
                            if let countdownM = banner.countdownM {
                                let countdownText: String = {
                                    if countdownM <= 0 { return Str.navNow.get(lang) }
                                    let formatted = Format.metres(Double(countdownM))
                                    return banner.approximate ? "~\(formatted)" : formatted
                                }()
                                Text(countdownText)
                                    .font(SnText.display.monospacedDigit())
                                    .lineLimit(1)
                                    .accessibilityIdentifier("nav.banner.countdown")
                            }
                            let primaryText = banner.primary.text.isBlank
                                ? (navigation.arrived ? Str.arrived.get(lang) : navigation.destination.label(lang))
                                : banner.primary.text
                            Text(primaryText)
                                .font(SnText.headline)
                                .lineLimit(2)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("nav.banner.primary")
                            if lang != .ja, let anchorJa = banner.anchorJa, !anchorJa.isBlank {
                                Text(anchorJa)
                                    .font(SnText.caption)
                                    .opacity(0.92)
                                    .lineLimit(1)
                                    .padding(.horizontal, 6)
                                    .padding(.vertical, 2)
                                    .background(Color.white.opacity(0.18), in: RoundedRectangle(cornerRadius: SnRadius.xs, style: .continuous))
                                    .accessibilityIdentifier("nav.banner.anchorJa")
                            }
                        } else if navigation.arrived {
                            Text(Str.arrived.get(lang)).font(SnText.title)
                            Text(navigation.destination.label(lang)).font(SnText.callout).opacity(0.9)
                        } else {
                            Text(navigation.destination.label(lang)).font(SnText.headline).lineLimit(2)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if let bannerImage {
                        SidecarThumbImage(image: bannerImage, side: 36, identifier: "nav.banner.sidecarThumb")
                    }
                }
                .padding(.horizontal, SnSpace.s4)
                .padding(.vertical, SnSpace.s3)
            }

            if let transition = nav?.transition {
                TransitionCueRow(transition: transition, lang: lang)
            }

            if let lookahead = banner?.lookahead, !lookahead.text.text.isBlank {
                HStack(spacing: SnSpace.s2) {
                    Image(systemName: navGlyphSystemName(lookahead.glyph))
                        .font(.caption.weight(.bold))
                        .accessibilityHidden(true)
                    Text(lookahead.text.text)
                        .font(SnText.caption)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, SnSpace.s4)
                .padding(.vertical, 6)
                .background(Color.black.opacity(0.16))
                .accessibilityIdentifier("nav.banner.lookahead")
            }
        }
        .foregroundStyle(SnColor.onAccent)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(toneColor, in: RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
        .clipShape(RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
        .shadow(color: SnColor.ink.opacity(0.2), radius: 8, y: 3)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("nav.banner")
    }
}

private struct TransitionCueRow: View {
    let transition: TransitionState
    let lang: Lang

    var body: some View {
        let wrongStopText: String? = {
            guard transition.stage == "wrong_stop", let observed = transition.observedStop else { return nil }
            return Str.wrongStopBadge(observed.shortName, transition.to.shortName).get(lang)
        }()
        let doorText: String? = {
            guard let exit = transition.door?.exit else { return nil }
            switch exit {
            case "front": return Str.doorFront.get(lang)
            case "rear": return Str.doorRear.get(lang)
            case "left": return Str.doorLeft.get(lang)
            case "right": return Str.doorRight.get(lang)
            default: return nil
            }
        }()
        let hasContent = wrongStopText != nil || !transition.stops.isEmpty || doorText != nil

        if hasContent {
            VStack(alignment: .leading, spacing: 4) {
                if let wrongStopText {
                    Text(wrongStopText)
                        .font(SnText.caption.weight(.bold))
                        .padding(.horizontal, 8)
                        .padding(.vertical, 4)
                        .background(Color.black.opacity(0.26), in: RoundedRectangle(cornerRadius: SnRadius.xs, style: .continuous))
                        .accessibilityIdentifier("nav.banner.wrongStop")
                }
                if !transition.stops.isEmpty {
                    HStack(spacing: 4) {
                        ForEach(Array(transition.stops.enumerated()), id: \.offset) { _, stop in
                            let isTarget = stop == transition.to.shortName
                            let isObserved = stop == transition.observedStop?.shortName
                            Text(stop)
                                .font(SnText.micro.monospacedDigit())
                                .foregroundStyle(isTarget ? SnColor.ink : SnColor.onAccent)
                                .padding(.horizontal, 6)
                                .padding(.vertical, 2)
                                .background(
                                    isTarget
                                        ? SnColor.onAccent
                                        : (isObserved ? Color.black.opacity(0.32) : Color.white.opacity(0.18)),
                                    in: Capsule()
                                )
                        }
                    }
                }
                if let doorText {
                    Text(doorText)
                        .font(SnText.caption)
                        .opacity(0.92)
                        .accessibilityIdentifier("nav.banner.door")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, SnSpace.s4)
            .padding(.bottom, SnSpace.s2)
        }
    }
}

private func navGlyphSystemName(_ glyph: String) -> String {
    switch glyph {
    case "turn_left": return "arrow.turn.up.left"
    case "turn_right": return "arrow.turn.up.right"
    case "slight_left": return "arrow.up.left"
    case "slight_right": return "arrow.up.right"
    case "u_turn": return "arrow.uturn.down"
    case "elevator_up", "escalator_up", "stairs_up", "ramp_up": return "arrow.up"
    case "elevator_down", "escalator_down", "stairs_down", "ramp_down": return "arrow.down"
    case "moving_walkway": return "arrow.forward"
    case "gate": return "rectangle.portrait.and.arrow.right"
    case "arrive": return "mappin.and.ellipse"
    case "warning": return "exclamationmark.triangle.fill"
    case "start", "continue": return "arrow.up"
    default: return "arrow.up"
    }
}

/// Floor rail, 2D/3D, Single floor / All floors, and re-centre, floating at the trailing edge.
struct MapControls: View {
    let floors: [FloorGroup]
    /// Every storey top-down with its ordinal (`FloorRailModel.railFloors`).
    let rail: [RailFloor]
    let activeFloor: Int
    let routeFloors: Set<Int>
    /// Only these storeys on the rail (a route paged floor by floor), or nil for every storey.
    var railFloors: Set<Int>? = nil
    /// During active navigation the floor rail collapses to a single current-floor chip until tapped.
    var navigating: Bool = false
    let is3D: Bool
    let showRecenter: Bool
    let lang: Lang
    /// Search results per floor index, badged on the rail and its steppers.
    var counts: [Int: Int] = [:]
    var cutawayMode: CutawayMode = .singleFloor
    var explode: Double = FloorRailModel.defaultExplode
    /// Floor index where the user is currently located, or nil when no position exists.
    var hereFloor: Int? = nil
    /// Camera azimuth in radians; drives Compass button visibility (> 0.05 rad) and needle rotation.
    var cameraAzimuthRad: Double = 0
    let onFloor: (Int) -> Void
    let onMode: () -> Void
    var onCutawayMode: (CutawayMode) -> Void = { _ in }
    var onExplode: (Double) -> Void = { _ in }
    let onRecenter: () -> Void
    var onLocate: () -> Void = {}
    var onResetNorth: () -> Void = {}
    /// Each control's frame in window coordinates as it moves, by name, and nil once it is gone.
    let onObstacle: (String, CGRect?) -> Void

    var body: some View {
        let shown = railFloors.map { only in rail.filter { only.contains($0.index) } } ?? rail
        let stacked = is3D && cutawayMode == .stack ? FloorRailModel.stackedFloors(rail, activeIndex: activeFloor) : []
        VStack(alignment: .trailing, spacing: SnSpace.s2) {
            if StationController.isCompassVisible(azimuthRad: cameraAzimuthRad, is3D: is3D) {
                Button(action: onResetNorth) {
                    Image(systemName: "location.north.fill")
                        .font(.system(size: 18, weight: .bold))
                        .foregroundStyle(SnColor.dest)
                        .rotationEffect(.radians(cameraAzimuthRad))
                        .frame(width: SnSpace.hit + 4, height: SnSpace.hit + 4)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                .accessibilityLabel(Str.northUp.get(lang))
                .accessibilityShowsLargeContentViewer {
                    Label(Str.northUp.get(lang), systemImage: "location.north.fill")
                }
                .accessibilityIdentifier("map.compass")
                .reportRect { onObstacle("compass", $0) }
            }
            FloorRail(floors: floors, rail: shown, activeFloor: activeFloor, routeFloors: routeFloors, hereFloor: hereFloor, counts: counts, stacked: stacked, navigating: navigating, lang: lang, onFloor: onFloor)
                .reportRect { onObstacle("rail", $0) }
            Button(action: onMode) {
                Text(is3D ? "2D" : "3D")
                    .font(SnText.sign)
                    .foregroundStyle(SnColor.ink)
                    // The button keeps its size at large Dynamic Type; the label shrinks to fit it.
                    .lineLimit(1)
                    .minimumScaleFactor(0.5)
                    .padding(.horizontal, 4)
                    .frame(width: SnSpace.hit + 4, height: SnSpace.hit + 4)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            .accessibilityLabel((is3D ? Str.view2d : Str.view3d).get(lang))
            .accessibilityShowsLargeContentViewer {
                Text(is3D ? "2D" : "3D")
            }
            .accessibilityIdentifier("map.mode")
            .reportRect { onObstacle("mode", $0) }
            if is3D {
                LayersControl(rail: rail, activeFloor: activeFloor, mode: cutawayMode, explode: explode, lang: lang, onMode: onCutawayMode, onExplode: onExplode)
                    .reportRect { onObstacle("layers", $0) }
            }
            if showRecenter {
                IconButton(systemName: "location.north.line.fill", label: Str.recenter.get(lang), action: onRecenter)
                    .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .accessibilityShowsLargeContentViewer {
                        Label(Str.recenter.get(lang), systemImage: "location.north.line.fill")
                    }
                    .accessibilityIdentifier("map.recenter")
                    .reportRect { onObstacle("recenter", $0) }
            } else {
                IconButton(
                    systemName: "location.fill",
                    label: Str.locate.get(lang),
                    tint: hereFloor != nil ? SnColor.route : SnColor.ink2,
                    action: onLocate
                )
                .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                .accessibilityShowsLargeContentViewer {
                    Label(Str.locate.get(lang), systemImage: "location.fill")
                }
                .accessibilityIdentifier("map.locate")
                .reportRect { onObstacle("locate", $0) }
            }
        }
    }
}

/// Single floor / All floors with a collapsible popover. The resting control is a compact pill;
/// tapping it opens a popover with a segmented mode switch and (when stacking) a spread slider.
/// The popover auto-dismisses on floor change or tap outside.
private struct LayersControl: View {
    let rail: [RailFloor]
    let activeFloor: Int
    let mode: CutawayMode
    let explode: Double
    let lang: Lang
    let onMode: (CutawayMode) -> Void
    let onExplode: (Double) -> Void

    @State private var open = false

    var body: some View {
        let stack = mode == .stack
        let storeys = FloorRailModel.stackStoreys(rail, activeIndex: activeFloor)
        let limit = FloorRailModel.explodeMax(storeys)
        let drawn = FloorRailModel.effectiveExplode(explode, mode: mode, storeys: storeys)
        VStack(alignment: .trailing, spacing: SnSpace.s2) {
            Button { open.toggle() } label: {
                HStack(spacing: SnSpace.s1) {
                    Image(systemName: "square.3.layers.3d")
                        .font(.system(size: 15, weight: .semibold))
                    Text(stack ? "\(String(format: "%.1f", drawn))×" : Str.singleFloor.get(lang))
                        .font(SnText.micro)
                        .lineLimit(1)
                }
                .foregroundStyle(SnColor.ink)
                .padding(.horizontal, SnSpace.s2)
                .frame(minWidth: SnSpace.hit + 4, minHeight: SnSpace.hit + 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            .accessibilityLabel(Str.floorLayers.get(lang))
            .accessibilityValue(stack ? "\(Str.allFloors.get(lang)), \(String(format: "%.1f", drawn))×" : Str.singleFloor.get(lang))
            .accessibilityShowsLargeContentViewer {
                Label(Str.floorLayers.get(lang), systemImage: "square.3.layers.3d")
            }
            .accessibilityIdentifier("map.layers")
            .popover(isPresented: $open, attachmentAnchor: .rect(.bounds), arrowEdge: .trailing) {
                VStack(alignment: .leading, spacing: SnSpace.s2) {
                    HStack(spacing: 0) {
                        layerModeButton(.singleFloor, label: Str.singleFloor.get(lang), selected: !stack, id: "map.layers.single") {
                            onMode(.singleFloor)
                            open = false
                        }
                        layerModeButton(.stack, label: Str.allFloors.get(lang), selected: stack, id: "map.layers.stack") {
                            onMode(.stack)
                        }
                    }
                    .background(RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous).fill(.quaternary))
                    if stack {
                        VStack(alignment: .leading, spacing: 2) {
                            Text("\(Str.explode.get(lang))  \(String(format: "%.1f", drawn))×")
                                .font(SnText.caption)
                                .foregroundStyle(SnColor.ink2)
                            Slider(
                                value: Binding(get: { min(max(explode, 1), FloorRailModel.explodeMaxShort) }, set: onExplode),
                                in: 1...FloorRailModel.explodeMaxShort
                            )
                            .tint(SnColor.brand)
                            .accessibilityLabel(Str.explode.get(lang))
                            .accessibilityIdentifier("map.layers.spread")
                            if explode > limit + 0.01 {
                                Text(Str.explodeLimited(storeys, Self.trimmed(limit)).get(lang))
                                    .font(SnText.caption)
                                    .foregroundStyle(SnColor.ink2)
                                    .accessibilityIdentifier("map.layers.hint")
                            }
                        }
                    }
                }
                .padding(SnSpace.s3)
                .frame(width: 210)
                .presentationCompactAdaptation(.popover)
            }
        }
        .onChange(of: activeFloor) { _, _ in open = false }
    }

    private func layerModeButton(_ m: CutawayMode, label: String, selected: Bool, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(label)
                .font(SnText.caption)
                .foregroundStyle(selected ? SnColor.ink : SnColor.ink2)
                .lineLimit(1)
                .padding(.vertical, SnSpace.s1)
                .padding(.horizontal, SnSpace.s2)
                .frame(maxWidth: .infinity)
                .background(selected ? SnColor.surface : Color.clear, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityIdentifier(id)
    }

    /// `1.15`, `1.6`, `2`: the clamp as the hint says it.
    static func trimmed(_ k: Double) -> String {
        var text = String(format: "%.2f", k)
        while text.hasSuffix("0") { text.removeLast() }
        if text.hasSuffix(".") { text.removeLast() }
        return text
    }
}

/// Floor switcher (`FloorRail.tsx`): top storey first; the one in view is an ink tag; storeys the
/// route touches carry a route-blue bar. Up to six storeys it shows them all at natural height.
/// A taller station renders every floor in a bounded vertical scroll viewport (`5.5` rows tall so
/// a half-row peek signals scrollability) with top/bottom edge fades, off-screen route/result cues,
/// a bracket over the storeys "All floors" stacks, and a pinned button to every floor in a grouped
/// sheet (`FloorRailModel`).
/// While `navigating` it collapses to a single current-floor chip (tap to expand); picking a floor
/// collapses it again.
struct FloorRail: View {
    let floors: [FloorGroup]
    let rail: [RailFloor]
    let activeFloor: Int
    let routeFloors: Set<Int>
    var hereFloor: Int? = nil
    var counts: [Int: Int] = [:]
    var stacked: Set<Int> = []
    var navigating = false
    let lang: Lang
    let onFloor: (Int) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var expanded = false
    @State private var gridOpen = false
    @State private var scrollOffset: CGFloat = 0
    @State private var lastScrollRow: Int? = nil
    @State private var suppressHapticsUntil: Date = .distantPast

    var body: some View {
        Group {
            if navigating && !expanded && floors.count > 1 && floors.indices.contains(activeFloor) {
                chip
            } else {
                fullRail
            }
        }
        // Entering or leaving active navigation collapses the rail to its chip and closes the grid.
        .onChange(of: navigating) {
            expanded = false
            gridOpen = false
            scrollOffset = expectedScrollOffset()
            lastScrollRow = nil
        }
    }

    private func expectedScrollOffset() -> CGFloat {
        guard FloorRailModel.isScrollable(rail.count) else { return 0 }
        let rowHeight = Double(SnSpace.hit)
        let contentViewportHeight = rowHeight * FloorRailModel.railVisibleRows
        let activePosition = rail.firstIndex(where: { $0.index == activeFloor }) ?? 0
        return CGFloat(
            FloorRailModel.centeredScrollOffset(
                activePosition: activePosition,
                count: rail.count,
                rowHeight: rowHeight,
                viewportHeight: contentViewportHeight
            )
        )
    }

    /// Picking a floor (a pill or the grid) collapses the active-navigation rail back to its chip.
    private func pick(_ index: Int) {
        expanded = false
        gridOpen = false
        onFloor(index)
    }

    private func triggerSelectionHaptic() {
        UISelectionFeedbackGenerator().selectionChanged()
    }

    private var chip: some View {
        let current = floors[activeFloor]
        return Button {
            scrollOffset = expectedScrollOffset()
            lastScrollRow = nil
            expanded = true
        } label: {
            VStack(spacing: 1) {
                Text(current.shortName)
                    .font(SnText.sign)
                    .foregroundStyle(SnColor.onAccent)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                Image(systemName: "chevron.up.chevron.down")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(SnColor.onAccent.opacity(0.85))
                    .accessibilityHidden(true)
            }
            .frame(width: 48, height: SnSpace.hit)
            .background(SnColor.ink, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            .overlay(alignment: .leading) {
                if activeFloor == hereFloor { HereDot(onInk: true) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(4)
        .background {
            Color.clear
                .contentShape(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
                .gesture(DragGesture(minimumDistance: 0).onChanged { _ in })
        }
        .material(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
        .accessibilityLabel("\(Str.floor.get(lang)) \(current.shortName) · \(Str.expandFloors.get(lang))")
        .accessibilityShowsLargeContentViewer {
            Text("\(Str.floor.get(lang)) \(current.shortName)")
        }
        .accessibilityIdentifier("floor.chip")
    }

    @ViewBuilder private var fullRail: some View {
        let scrollable = FloorRailModel.isScrollable(rail.count)
        let rowHeight = SnSpace.hit
        let verticalPadding: CGFloat = 4
        let viewportHeight = rowHeight * CGFloat(FloorRailModel.railVisibleRows)
        let cues: RailScrollCues = scrollable
            ? FloorRailModel.scrollCues(
                rail,
                scrollOffset: Double(scrollOffset),
                viewportHeight: Double(viewportHeight),
                rowHeight: Double(rowHeight),
                routeFloors: routeFloors,
                counts: counts
            )
            : RailScrollCues(canScrollUp: false, canScrollDown: false, routeAbove: false, routeBelow: false, countAbove: 0, countBelow: 0)

        VStack(spacing: 0) {
            if scrollable {
                ScrollViewReader { proxy in
                    ScrollView(.vertical, showsIndicators: false) {
                        VStack(spacing: 0) {
                            ForEach(rail, id: \.index) { entry in
                                let index = entry.index
                                FloorButton(
                                    name: floors[index].shortName,
                                    active: index == activeFloor,
                                    onRoute: routeFloors.contains(index),
                                    isHere: index == hereFloor,
                                    count: counts[index] ?? 0,
                                    stacked: stacked.contains(index),
                                    lang: lang,
                                    action: {
                                        triggerSelectionHaptic()
                                        pick(index)
                                    }
                                )
                                .id(index)
                            }
                        }
                        .padding(.horizontal, 4)
                        .padding(.vertical, verticalPadding)
                        .background(
                            GeometryReader { geo in
                                Color.clear.preference(
                                    key: FloorRailScrollOffsetKey.self,
                                    value: -geo.frame(in: .named("floor-rail-scroll")).minY
                                )
                            }
                        )
                    }
                    .coordinateSpace(.named("floor-rail-scroll"))
                    .scrollBounceBehavior(.basedOnSize)
                    .frame(width: 56, height: viewportHeight + verticalPadding * 2)
                    .accessibilityIdentifier("floor.scroll")
                    .onPreferenceChange(FloorRailScrollOffsetKey.self) { next in
                        let clamped = max(0, next)
                        if abs(clamped - scrollOffset) > 0.5 {
                            scrollOffset = clamped
                        }
                        let row = FloorRailModel.scrollRowTick(
                            scrollOffset: Double(clamped),
                            rowHeight: Double(rowHeight),
                            count: rail.count
                        )
                        if let prev = lastScrollRow, prev != row, Date() >= suppressHapticsUntil {
                            triggerSelectionHaptic()
                        }
                        lastScrollRow = row
                    }
                    .mask {
                        VStack(spacing: 0) {
                            LinearGradient(
                                colors: [cues.canScrollUp ? .clear : .black, .black],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                            .frame(height: 18)
                            Color.black
                            LinearGradient(
                                colors: [.black, cues.canScrollDown ? .clear : .black],
                                startPoint: .top,
                                endPoint: .bottom
                            )
                            .frame(height: 18)
                        }
                    }
                    .overlay(alignment: .top) {
                        if cues.routeAbove || cues.countAbove > 0 {
                            OffscreenEdgeCue(
                                above: true,
                                route: cues.routeAbove,
                                count: cues.countAbove,
                                lang: lang
                            )
                        }
                    }
                    .overlay(alignment: .bottom) {
                        if cues.routeBelow || cues.countBelow > 0 {
                            OffscreenEdgeCue(
                                above: false,
                                route: cues.routeBelow,
                                count: cues.countBelow,
                                lang: lang
                            )
                        }
                    }
                    .onAppear {
                        scrollOffset = expectedScrollOffset()
                        lastScrollRow = nil
                        suppressHapticsUntil = Date().addingTimeInterval(0.2)
                        if rail.contains(where: { $0.index == activeFloor }) {
                            proxy.scrollTo(activeFloor, anchor: .center)
                        }
                    }
                    .onChange(of: activeFloor) { _, nextFloor in
                        guard rail.contains(where: { $0.index == nextFloor }) else { return }
                        suppressHapticsUntil = Date().addingTimeInterval(0.35)
                        if reduceMotion {
                            proxy.scrollTo(nextFloor, anchor: .center)
                        } else {
                            withAnimation(.easeInOut(duration: 0.25)) {
                                proxy.scrollTo(nextFloor, anchor: .center)
                            }
                        }
                    }
                    .onChange(of: rail.count) { _, _ in
                        guard rail.contains(where: { $0.index == activeFloor }) else { return }
                        scrollOffset = expectedScrollOffset()
                        lastScrollRow = nil
                        suppressHapticsUntil = Date().addingTimeInterval(0.2)
                        proxy.scrollTo(activeFloor, anchor: .center)
                    }
                }
                Rectangle()
                    .fill(SnColor.hairline)
                    .frame(width: 32, height: 1)
                    .padding(.vertical, 3)
                Button { gridOpen = true } label: {
                    Image(systemName: "square.grid.2x2")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(SnColor.ink2)
                        .frame(width: 48, height: 36)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Str.allFloorsOpen.get(lang))
                .accessibilityShowsLargeContentViewer {
                    Label(Str.allFloorsOpen.get(lang), systemImage: "square.grid.2x2")
                }
                .accessibilityIdentifier("floor.all")
            } else {
                ForEach(rail, id: \.index) { entry in
                    let index = entry.index
                    FloorButton(
                        name: floors[index].shortName,
                        active: index == activeFloor,
                        onRoute: routeFloors.contains(index),
                        isHere: index == hereFloor,
                        count: counts[index] ?? 0,
                        stacked: false,
                        lang: lang,
                        action: {
                            triggerSelectionHaptic()
                            pick(index)
                        }
                    )
                }
            }
        }
        .padding(.top, scrollable ? 0 : 4)
        .padding(.bottom, 4)
        .padding(.horizontal, scrollable ? 0 : 4)
        .background {
            // Swallow stray touches on rail padding/divider so gestures never pan the map underneath.
            Color.clear
                .contentShape(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
                .gesture(DragGesture(minimumDistance: 0).onChanged { _ in })
        }
        .material(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Str.floors.get(lang))
        .sheet(isPresented: $gridOpen) {
            AllFloorsSheet(floors: floors, rail: rail, activeFloor: activeFloor, routeFloors: routeFloors, hereFloor: hereFloor, counts: counts, stacked: stacked, lang: lang) { index in
                pick(index)
            }
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
    }
}

private struct FloorRailScrollOffsetKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = nextValue()
    }
}

/// Compact edge cue signaling route floors or category results scrolled off the visible rail window.
private struct OffscreenEdgeCue: View {
    let above: Bool
    let route: Bool
    let count: Int
    let lang: Lang

    var body: some View {
        HStack(spacing: 3) {
            if route {
                Capsule()
                    .fill(SnColor.route)
                    .frame(width: 16, height: 3)
            }
            if count > 0 {
                Circle()
                    .fill(SnColor.dest)
                    .frame(width: 6, height: 6)
            }
        }
        .padding(.top, above ? 2 : 0)
        .padding(.bottom, above ? 0 : 2)
        .allowsHitTesting(false)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            [
                (above ? Str.floorsAbove : Str.floorsBelow).get(lang),
                route ? Str.onRoute.get(lang) : nil,
                count > 0 ? "\(count)" : nil,
            ]
            .compactMap { $0 }
            .joined(separator: ", ")
        )
        .accessibilityIdentifier(above ? "floor.offscreen.above" : "floor.offscreen.below")
    }
}

private struct RouteBar: View {
    let onInk: Bool

    var body: some View {
        Capsule()
            .fill(onInk ? SnColor.surface : SnColor.route)
            .frame(width: 3, height: 18)
            .padding(.trailing, 3)
    }
}

private struct CountBadge: View {
    let count: Int

    var body: some View {
        Text("\(count)")
            .font(.system(size: 10, weight: .bold).monospacedDigit())
            .foregroundStyle(SnColor.onAccent)
            .padding(.horizontal, 4)
            .frame(minWidth: 16, minHeight: 16)
            .background(SnColor.dest, in: Capsule())
            .overlay(Capsule().stroke(SnColor.surface, lineWidth: 1.5))
            .offset(x: 3, y: -3)
            .accessibilityShowsLargeContentViewer {
                Text("\(count)")
            }
    }
}

/// Crisp subtle blue location dot marking the user's current floor on the floor rail.
private struct HereDot: View {
    let onInk: Bool

    var body: some View {
        Circle()
            .fill(SnColor.route)
            .frame(width: 6, height: 6)
            .overlay(Circle().stroke(onInk ? SnColor.ink : SnColor.surface, lineWidth: 1.5))
            .padding(.leading, 4)
    }
}

private struct FloorButton: View {
    let name: String
    let active: Bool
    let onRoute: Bool
    var isHere = false
    var count = 0
    var stacked = false
    let lang: Lang
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(name)
                .font(SnText.sign)
                .foregroundStyle(active ? SnColor.onAccent : SnColor.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .frame(width: 48, height: SnSpace.hit)
                .background(active ? SnColor.ink : Color.clear, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                .overlay(alignment: .leading) {
                    // "All floors" stacks this storey: a bracket down the rail's leading edge.
                    if stacked {
                        Rectangle().fill(SnColor.ink2.opacity(0.55)).frame(width: 2.5).padding(.leading, 1)
                    }
                    if isHere {
                        HereDot(onInk: active)
                    }
                }
                .overlay(alignment: .trailing) {
                    if onRoute { RouteBar(onInk: active) }
                }
                .overlay(alignment: .topTrailing) {
                    if count > 0 { CountBadge(count: count) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(Str.floor.get(lang)) \(name)")
        .accessibilityValue([isHere ? Str.youAreHere.get(lang) : nil, onRoute ? Str.onRoute.get(lang) : nil, stacked ? Str.stackedFloors.get(lang) : nil, count > 0 ? "\(count)" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityShowsLargeContentViewer {
            if count > 0 {
                Text("\(name) (\(count))")
            } else {
                Text(name)
            }
        }
        .accessibilityIdentifier("floor.\(name)")
    }
}

/// Every floor of a tall station in one grouped grid, one tap from the compact rail.
private struct AllFloorsSheet: View {
    let floors: [FloorGroup]
    let rail: [RailFloor]
    let activeFloor: Int
    let routeFloors: Set<Int>
    let hereFloor: Int?
    let counts: [Int: Int]
    let stacked: Set<Int>
    let lang: Lang
    let onPick: (Int) -> Void

    private let columns = Array(repeating: GridItem(.flexible(), spacing: SnSpace.s2), count: 4)

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: SnSpace.s3) {
                Text(Str.allFloorsOpen.get(lang))
                    .font(SnText.headline)
                    .foregroundStyle(SnColor.ink)
                    .accessibilityAddTraits(.isHeader)
                ForEach(FloorRailModel.floorGroups(rail)) { group in
                    Text(title(group.key))
                        .font(SnText.caption)
                        .foregroundStyle(SnColor.ink2)
                        .accessibilityAddTraits(.isHeader)
                    LazyVGrid(columns: columns, spacing: SnSpace.s2) {
                        ForEach(group.floors, id: \.index) { floor in
                            cell(floor.index)
                        }
                    }
                }
            }
            .padding(SnSpace.s4)
        }
        .background(SnColor.paper)
        .accessibilityIdentifier("floor.grid")
    }

    private func title(_ key: FloorGroupKey) -> String {
        switch key {
        case .above: return Str.floorsGroupAbove.get(lang)
        case .ground: return Str.floorsGroupGround.get(lang)
        case .below: return Str.floorsGroupBelow.get(lang)
        }
    }

    private func cell(_ index: Int) -> some View {
        let active = index == activeFloor
        let name = floors[index].shortName
        let count = counts[index] ?? 0
        let onRoute = routeFloors.contains(index)
        let isHere = index == hereFloor
        return Button { onPick(index) } label: {
            Text(name)
                .font(SnText.sign)
                .foregroundStyle(active ? SnColor.onAccent : SnColor.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .frame(maxWidth: .infinity, minHeight: SnSpace.hit)
                .background(active ? SnColor.ink : SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
                .overlay(alignment: .leading) {
                    if isHere { HereDot(onInk: active) }
                }
                .overlay(alignment: .trailing) {
                    if onRoute { RouteBar(onInk: active) }
                }
                .overlay(alignment: .topTrailing) {
                    if count > 0 { CountBadge(count: count) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(Str.floor.get(lang)) \(name)")
        .accessibilityValue([isHere ? Str.youAreHere.get(lang) : nil, onRoute ? Str.onRoute.get(lang) : nil, stacked.contains(index) ? Str.stackedFloors.get(lang) : nil, count > 0 ? "\(count)" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier("floor.grid.\(name)")
    }
}

/// The prompt shown while the next tap moves the demo traveller, or while confirming a map-picked endpoint.
struct PromptBar: View {
    let text: String
    let cancel: String
    var confirm: String? = nil
    var onConfirm: (() -> Void)? = nil
    let onCancel: () -> Void

    var body: some View {
        if let confirm, let onConfirm {
            VStack(alignment: .leading, spacing: SnSpace.s2) {
                Text(text)
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: SnSpace.s2) {
                    Button(action: onCancel) {
                        Text(cancel).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SnButtonStyle(kind: .soft, small: true))
                    .accessibilityIdentifier("pick.cancel")
                    Button(action: onConfirm) {
                        Text(confirm).frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SnButtonStyle(kind: .primary, small: true))
                    .accessibilityIdentifier("pick.confirm")
                }
            }
            .padding(.horizontal, SnSpace.s3)
            .padding(.vertical, SnSpace.s2)
            .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        } else {
            HStack(spacing: SnSpace.s2) {
                Text(text).font(SnText.callout).foregroundStyle(SnColor.ink)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, 10)
                SnButton(cancel, .soft, small: true, expand: false, action: onCancel)
                    .accessibilityIdentifier("teleport.cancel")
            }
            .padding(.leading, SnSpace.s4)
            .padding(.trailing, SnSpace.s1)
            .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
        }
    }
}

/// Fixed centre-pin crosshair drawn over the centre of the free map area during map-pick mode.
struct MapPickCrosshair: View {
    let slot: RouteEndpointSlot

    var body: some View {
        let accent = slot == .origin ? SnColor.route : SnColor.brand
        Canvas { context, size in
            let cx = size.width / 2
            let cy = size.height / 2
            let gap: CGFloat = 6
            let arm: CGFloat = 14
            let strokes: [(Color, CGFloat)] = [
                (SnColor.surface.opacity(0.85), 3),
                (SnColor.ink.opacity(0.55), 1.5),
            ]
            for (color, width) in strokes {
                var path = Path()
                path.move(to: CGPoint(x: cx - arm, y: cy))
                path.addLine(to: CGPoint(x: cx - gap, y: cy))
                path.move(to: CGPoint(x: cx + gap, y: cy))
                path.addLine(to: CGPoint(x: cx + arm, y: cy))
                path.move(to: CGPoint(x: cx, y: cy + gap))
                path.addLine(to: CGPoint(x: cx, y: cy + arm))
                context.stroke(path, with: .color(color), style: StrokeStyle(lineWidth: width, lineCap: .round))
            }
            let outerDot = CGRect(x: cx - 5, y: cy - 5, width: 10, height: 10)
            context.fill(Path(ellipseIn: outerDot), with: .color(SnColor.surface))
            let innerDot = CGRect(x: cx - 3.5, y: cy - 3.5, width: 7, height: 7)
            context.fill(Path(ellipseIn: innerDot), with: .color(accent))

            let headY = cy - 14
            var stem = Path()
            stem.move(to: CGPoint(x: cx, y: cy - 3))
            stem.addLine(to: CGPoint(x: cx, y: headY + 5))
            context.stroke(stem, with: .color(SnColor.surface), style: StrokeStyle(lineWidth: 4, lineCap: .round))
            context.stroke(stem, with: .color(accent), style: StrokeStyle(lineWidth: 2, lineCap: .round))

            let shadowRect = CGRect(x: cx - 8, y: headY + 1.5 - 8, width: 16, height: 16)
            context.fill(Path(ellipseIn: shadowRect), with: .color(SnColor.ink.opacity(0.22)))
            let headRect = CGRect(x: cx - 7.5, y: headY - 7.5, width: 15, height: 15)
            context.fill(Path(ellipseIn: headRect), with: .color(accent))
            context.stroke(Path(ellipseIn: headRect), with: .color(SnColor.surface), lineWidth: 2)
            let centerHole = CGRect(x: cx - 2.5, y: headY - 2.5, width: 5, height: 5)
            context.fill(Path(ellipseIn: centerHole), with: .color(SnColor.surface))
        }
        .frame(width: 48, height: 48)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

struct ErrorBanner: View {
    let text: String

    var body: some View {
        Text(text)
            .font(SnText.caption)
            .foregroundStyle(SnColor.dangerInk)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(SnSpace.s3)
            .background(SnColor.dangerSoft, in: RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            .accessibilityIdentifier("error.banner")
    }
}

/// A short-lived message pill, also read out by VoiceOver, with an optional action chip (e.g. 5 s Undo).
struct ToastPill: View {
    let toast: Toast
    let lang: Lang
    let onDone: () -> Void
    var onAction: ((ToastAction) -> Void)? = nil

    var body: some View {
        Group {
            if let actionLabel = toast.actionLabel, let action = toast.action, let onAction {
                HStack(spacing: SnSpace.s2) {
                    Text(toast.text.get(lang))
                        .font(SnText.callout)
                        .foregroundStyle(SnColor.onAccent)
                        .lineLimit(2)
                    Button {
                        onAction(action)
                        onDone()
                    } label: {
                        Text(actionLabel.get(lang))
                            .font(SnText.callout.weight(.bold))
                            .foregroundStyle(SnColor.onAccent)
                            .lineLimit(1)
                            .padding(.horizontal, SnSpace.s3)
                            .padding(.vertical, 6)
                            .background(SnColor.onAccent.opacity(0.18), in: Capsule())
                            .frame(minHeight: 44)
                            .contentShape(Capsule())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("toast.action")
                }
                .padding(.leading, SnSpace.s4)
                .padding(.trailing, SnSpace.s2)
                .padding(.vertical, 2)
                .background(SnColor.ink.opacity(0.90), in: Capsule())
            } else {
                Text(toast.text.get(lang))
                    .font(SnText.callout)
                    .foregroundStyle(SnColor.onAccent)
                    .padding(.horizontal, SnSpace.s4)
                    .padding(.vertical, 10)
                    .background(SnColor.ink.opacity(0.88), in: Capsule())
            }
        }
        .accessibilityIdentifier("toast")
        .task(id: toast.id) {
            AccessibilityNotification.Announcement(toast.text.get(lang)).post()
            try? await Task.sleep(for: .milliseconds(toast.durationMs))
            if !Task.isCancelled { onDone() }
        }
    }
}

/// Compact, opt-in HUD pill rendered ONLY while field trace recording is actively ON.
/// Shows a pulsing red dot + tabular-figures monotonic clock (`REC MM:SS.t` at 10 Hz
/// for screen-recording frame sync), a `Mark` checkpoint button with count badge, and a Stop action.
struct FieldTraceHudPill: View {
    let startedMonotonicMs: Int64
    let markCount: Int
    let lang: Lang
    let onMark: () -> Void
    let onStop: () -> Void
    let onSnapshotPoll: () -> Void
    let onObstacle: (String, CGRect?) -> Void

    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var elapsedMs: Int64 = 0

    var body: some View {
        let clockText = FieldTraceRecorder.formatRecClock(elapsedMs)
        let markLabel = markCount > 0 ? "\(Str.fieldTraceMark.get(lang)) (\(markCount))" : Str.fieldTraceMark.get(lang)
        let dotAlpha: Double = {
            if reduceMotion { return 1.0 }
            let phase = Double(elapsedMs % 1000) / 1000.0
            return phase < 0.5 ? (1.0 - phase * 1.2) : (0.4 + (phase - 0.5) * 1.2)
        }()

        HStack(spacing: SnSpace.s1) {
            HStack(spacing: 6) {
                Circle()
                    .fill(SnColor.danger)
                    .frame(width: 8, height: 8)
                    .opacity(dotAlpha)
                    .accessibilityHidden(true)
                Text(clockText)
                    .font(SnText.sign)
                    .foregroundStyle(SnColor.ink)
                    .lineLimit(1)
            }
            .padding(.leading, SnSpace.s2)
            .padding(.trailing, SnSpace.s1)
            .accessibilityElement(children: .combine)
            .accessibilityLabel("\(Str.fieldTraceRecordingLabel.get(lang)) \(clockText)")
            .accessibilityIdentifier("fieldTrace.recPill")

            Button(action: onMark) {
                Text(markLabel)
                    .font(SnText.caption.weight(.bold).monospacedDigit())
                    .foregroundStyle(SnColor.brandInk)
                    .lineLimit(1)
                    .padding(.horizontal, SnSpace.s3)
                    .padding(.vertical, 6)
                    .background(SnColor.brandSoft, in: Capsule())
                    .frame(minWidth: SnSpace.hit, minHeight: SnSpace.hit)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .sensoryFeedback(.impact(weight: .light), trigger: markCount) { _, next in next > 0 }
            .accessibilityIdentifier("fieldTrace.markButton")

            Button(action: onStop) {
                Image(systemName: "stop.fill")
                    .font(.system(size: 12, weight: .bold))
                    .foregroundStyle(SnColor.danger)
                    .frame(width: 30, height: 30)
                    .background(SnColor.dangerSoft, in: Circle())
                    .frame(minWidth: SnSpace.hit, minHeight: SnSpace.hit)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(Str.fieldTraceStop.get(lang))
            .accessibilityIdentifier("fieldTrace.stopButton")
        }
        .padding(.horizontal, SnSpace.s2)
        .padding(.vertical, 2)
        .material(RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
        .reportRect { onObstacle("field_trace", $0) }
        .task(id: startedMonotonicMs) {
            var tick = 0
            while !Task.isCancelled {
                let nowMono = Int64(ProcessInfo.processInfo.systemUptime * 1000.0)
                elapsedMs = max(Int64(0), nowMono - startedMonotonicMs)
                if tick % 5 == 0 {
                    onSnapshotPoll()
                }
                tick += 1
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
    }
}
