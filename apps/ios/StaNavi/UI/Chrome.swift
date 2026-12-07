import SwiftUI

/// The top of the screen: menu and search field, or menu and the step under way while navigating.
struct TopChrome: View {
    let state: UiState
    let onMenu: () -> Void
    let onSearch: () -> Void

    var body: some View {
        let lang = state.lang
        HStack(alignment: .top, spacing: SnSpace.s2) {
            IconButton(systemName: "line.3.horizontal", label: Str.menu.get(lang), action: onMenu)
                .material(Circle())
                .accessibilityIdentifier("topbar.menu")
            if let navigation = state.phase.navigation {
                NavBanner(navigation: navigation, lang: lang)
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
private struct NavBanner: View {
    let navigation: Navigation
    let lang: Lang

    var body: some View {
        let guidance = navigation.plan.guidance
        let progressM = navigation.walk.progressM
        let step = guidance.flatMap { g -> GuideStep? in
            let index = RouteGeometry.step(g, at: progressM)
            return g.steps.indices.contains(index) ? g.steps[index] : nil
        }
        VStack(alignment: .leading, spacing: 2) {
            if navigation.arrived {
                Text(Str.arrived.get(lang)).font(SnText.title)
                Text(navigation.destination.label(lang)).font(SnText.callout).opacity(0.9)
            } else {
                Text(Format.metres((step?.cumulativeM ?? 0) - progressM)).font(SnText.display.monospacedDigit())
                Text(step?.instruction.get(lang) ?? "").font(SnText.headline).lineLimit(2)
            }
        }
        .foregroundStyle(SnColor.onAccent)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, SnSpace.s4)
        .padding(.vertical, SnSpace.s3)
        .background(navigation.arrived ? SnColor.ok : SnColor.route, in: RoundedRectangle(cornerRadius: SnRadius.lg, style: .continuous))
        .shadow(color: SnColor.ink.opacity(0.2), radius: 8, y: 3)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.updatesFrequently)
        .accessibilityIdentifier("nav.banner")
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
    let is3D: Bool
    let showRecenter: Bool
    let lang: Lang
    /// Search results per floor index, badged on the rail and its steppers.
    var counts: [Int: Int] = [:]
    var cutawayMode: CutawayMode = .singleFloor
    var explode: Double = FloorRailModel.defaultExplode
    let onFloor: (Int) -> Void
    let onMode: () -> Void
    var onCutawayMode: (CutawayMode) -> Void = { _ in }
    var onExplode: (Double) -> Void = { _ in }
    let onRecenter: () -> Void
    /// Each control's frame in window coordinates as it moves, by name, and nil once it is gone.
    let onObstacle: (String, CGRect?) -> Void

    var body: some View {
        let shown = railFloors.map { only in rail.filter { only.contains($0.index) } } ?? rail
        let stacked = is3D && cutawayMode == .stack ? FloorRailModel.stackedFloors(rail, activeIndex: activeFloor) : []
        VStack(alignment: .trailing, spacing: SnSpace.s2) {
            FloorRail(floors: floors, rail: shown, activeFloor: activeFloor, routeFloors: routeFloors, counts: counts, stacked: stacked, lang: lang, onFloor: onFloor)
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
            .accessibilityIdentifier("map.mode")
            .reportRect { onObstacle("mode", $0) }
            if is3D {
                LayersControl(rail: rail, activeFloor: activeFloor, mode: cutawayMode, explode: explode, lang: lang, onMode: onCutawayMode, onExplode: onExplode)
                    .reportRect { onObstacle("layers", $0) }
            }
            if showRecenter {
                IconButton(systemName: "location.north.line.fill", label: Str.recenter.get(lang), action: onRecenter)
                    .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .accessibilityIdentifier("map.recenter")
                    .reportRect { onObstacle("recenter", $0) }
            }
        }
    }
}

/// Single floor / All floors in one tap (`map.set_cutaway_mode`). The spread only means something
/// for the stack, so its slider shows there, with the clamp a tall stack puts on it.
private struct LayersControl: View {
    let rail: [RailFloor]
    let activeFloor: Int
    let mode: CutawayMode
    let explode: Double
    let lang: Lang
    let onMode: (CutawayMode) -> Void
    let onExplode: (Double) -> Void

    var body: some View {
        let stack = mode == .stack
        let storeys = FloorRailModel.stackStoreys(rail, activeIndex: activeFloor)
        let limit = FloorRailModel.explodeMax(storeys)
        let drawn = FloorRailModel.effectiveExplode(explode, mode: mode, storeys: storeys)
        VStack(alignment: .trailing, spacing: SnSpace.s2) {
            Button { onMode(stack ? .singleFloor : .stack) } label: {
                HStack(spacing: SnSpace.s1) {
                    Image(systemName: "square.3.layers.3d")
                        .font(.system(size: 15, weight: .semibold))
                    Text(stack ? Str.allFloors.get(lang) : "1F")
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
            .accessibilityIdentifier("map.layers")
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
                .padding(.horizontal, SnSpace.s3)
                .padding(.vertical, SnSpace.s1)
                .frame(width: 176)
                .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
            }
        }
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
/// route touches carry a route-blue bar. Up to seven storeys it shows them all. A taller station
/// gets the compact rail: five whole pills around the active floor, steppers that carry what lies
/// past either end, a `⋯` divider where the window skips storeys, a bracket over the storeys
/// "All floors" stacks, and a button to every floor in a grouped sheet (`FloorRailModel`).
struct FloorRail: View {
    let floors: [FloorGroup]
    let rail: [RailFloor]
    let activeFloor: Int
    let routeFloors: Set<Int>
    var counts: [Int: Int] = [:]
    var stacked: Set<Int> = []
    let lang: Lang
    let onFloor: (Int) -> Void

    @State private var offset = 0
    @State private var gridOpen = false

    var body: some View {
        let activePosition = max(0, rail.firstIndex { $0.index == activeFloor } ?? 0)
        let window = FloorRailModel.railWindow(count: rail.count, activePosition: activePosition, offset: offset)
        let range = FloorRailModel.offsetRange(count: rail.count, activePosition: activePosition)
        let past = FloorRailModel.offWindow(rail, window: window, routeFloors: routeFloors, counts: counts)
        VStack(spacing: 0) {
            if window.compact {
                RailStepper(up: true, past: past.above, enabled: offset > range.lowerBound, lang: lang) {
                    offset = min(max(offset - 1, range.lowerBound), range.upperBound)
                }
            }
            ForEach(FloorRailModel.railEntries(rail, window: window), id: \.self) { entry in
                switch entry {
                case let .gap(above, below):
                    Image(systemName: "ellipsis")
                        .font(.system(size: 11, weight: .bold))
                        .foregroundStyle(SnColor.ink3)
                        .frame(width: 48, height: 14)
                        .accessibilityLabel(Str.floorsGap(floors[rail[above].index].shortName, floors[rail[below].index].shortName).get(lang))
                case let .floor(position):
                    let index = rail[position].index
                    FloorButton(
                        name: floors[index].shortName,
                        active: index == activeFloor,
                        onRoute: routeFloors.contains(index),
                        count: counts[index] ?? 0,
                        stacked: window.compact && stacked.contains(index),
                        lang: lang,
                        action: { onFloor(index) }
                    )
                }
            }
            if window.compact {
                RailStepper(up: false, past: past.below, enabled: offset < range.upperBound, lang: lang) {
                    offset = min(max(offset + 1, range.lowerBound), range.upperBound)
                }
                Button { gridOpen = true } label: {
                    Image(systemName: "square.grid.2x2")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundStyle(SnColor.ink2)
                        .frame(width: 48, height: 36)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Str.allFloorsOpen.get(lang))
                .accessibilityIdentifier("floor.all")
            }
        }
        .padding(4)
        .material(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Str.floors.get(lang))
        // A new active floor centres the window on it again.
        .onChange(of: activeFloor) { offset = 0 }
        .onChange(of: rail.count) { offset = 0 }
        .sheet(isPresented: $gridOpen) {
            AllFloorsSheet(floors: floors, rail: rail, activeFloor: activeFloor, routeFloors: routeFloors, counts: counts, stacked: stacked, lang: lang) { index in
                onFloor(index)
                gridOpen = false
            }
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
    }
}

/// A compact-rail stepper: moves the window one floor and says what lies past this end.
private struct RailStepper: View {
    let up: Bool
    let past: OffWindow
    let enabled: Bool
    let lang: Lang
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: up ? "chevron.up" : "chevron.down")
                .font(.system(size: 13, weight: .bold))
                .foregroundStyle(enabled ? SnColor.ink2 : SnColor.ink4)
                .frame(width: 48, height: 32)
                .overlay(alignment: .trailing) {
                    if past.route { RouteBar(onInk: false) }
                }
                .overlay(alignment: .topTrailing) {
                    if past.count > 0 { CountBadge(count: past.count) }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel("\((up ? Str.floorsAbove : Str.floorsBelow).get(lang)) (\(past.floors))")
        .accessibilityValue([past.route ? Str.onRoute.get(lang) : nil, past.count > 0 ? "\(past.count)" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityIdentifier(up ? "floor.step.up" : "floor.step.down")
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
    }
}

private struct FloorButton: View {
    let name: String
    let active: Bool
    let onRoute: Bool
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
        .accessibilityValue([onRoute ? Str.onRoute.get(lang) : nil, stacked ? Str.stackedFloors.get(lang) : nil, count > 0 ? "\(count)" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier("floor.\(name)")
    }
}

/// Every floor of a tall station in one grouped grid, one tap from the compact rail.
private struct AllFloorsSheet: View {
    let floors: [FloorGroup]
    let rail: [RailFloor]
    let activeFloor: Int
    let routeFloors: Set<Int>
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
        return Button { onPick(index) } label: {
            Text(name)
                .font(SnText.sign)
                .foregroundStyle(active ? SnColor.onAccent : SnColor.ink)
                .lineLimit(1)
                .minimumScaleFactor(0.6)
                .frame(maxWidth: .infinity, minHeight: SnSpace.hit)
                .background(active ? SnColor.ink : SnColor.fill, in: RoundedRectangle(cornerRadius: SnRadius.sm, style: .continuous))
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
        .accessibilityValue([onRoute ? Str.onRoute.get(lang) : nil, stacked.contains(index) ? Str.stackedFloors.get(lang) : nil, count > 0 ? "\(count)" : nil].compactMap { $0 }.joined(separator: ", "))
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

/// A short-lived message pill, also read out by VoiceOver.
struct ToastPill: View {
    let toast: Toast
    let lang: Lang
    let onDone: () -> Void

    var body: some View {
        Text(toast.text.get(lang))
            .font(SnText.callout)
            .foregroundStyle(SnColor.onAccent)
            .padding(.horizontal, SnSpace.s4)
            .padding(.vertical, 10)
            .background(SnColor.ink.opacity(0.88), in: Capsule())
            .accessibilityIdentifier("toast")
            .task(id: toast.id) {
                AccessibilityNotification.Announcement(toast.text.get(lang)).post()
                try? await Task.sleep(for: .milliseconds(2200))
                if !Task.isCancelled { onDone() }
            }
    }
}
