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
/// Renders Rust `NavState.banner` as single source of truth without `.updatesFrequently`
/// so VoiceOver does not chatter on every distance tick.
private struct NavBanner: View {
    let navigation: Navigation
    let lang: Lang

    var body: some View {
        let nav = navigation.nav
        let banner = nav?.banner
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
            }
            .padding(.horizontal, SnSpace.s4)
            .padding(.vertical, SnSpace.s3)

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
            switch lang {
            case .ja: return "ここは \(observed.shortName) · \(transition.to.shortName) まで乗ったまま"
            case .en: return "This is \(observed.shortName) · stay on for \(transition.to.shortName)"
            }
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

/// Floor rail, 2D/3D, and re-centre, floating at the trailing edge.
struct MapControls: View {
    let floors: [FloorGroup]
    let activeFloor: Int
    let routeFloors: Set<Int>
    /// Only these storeys on the rail (a route paged floor by floor), or nil for every storey.
    var railFloors: Set<Int>? = nil
    /// During active navigation the floor rail collapses to a single current-floor chip until tapped.
    var navigating: Bool = false
    let is3D: Bool
    let showRecenter: Bool
    let lang: Lang
    let onFloor: (Int) -> Void
    let onMode: () -> Void
    let onRecenter: () -> Void
    /// Each control's frame in window coordinates as it moves, by name, and nil once it is gone.
    let onObstacle: (String, CGRect?) -> Void

    var body: some View {
        VStack(alignment: .trailing, spacing: SnSpace.s2) {
            FloorRail(
                floors: floors,
                activeFloor: activeFloor,
                routeFloors: routeFloors,
                only: railFloors,
                navigating: navigating,
                lang: lang,
                onFloor: onFloor
            )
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
            if showRecenter {
                IconButton(systemName: "location.north.line.fill", label: Str.recenter.get(lang), action: onRecenter)
                    .material(RoundedRectangle(cornerRadius: SnRadius.md, style: .continuous))
                    .accessibilityIdentifier("map.recenter")
                    .reportRect { onObstacle("recenter", $0) }
            }
        }
    }
}

/// Floor switcher (`FloorRail.tsx`): every storey (or only `only`) always visible outside nav;
/// during active navigation it collapses to a single chip that expands on tap and collapses on select.
private struct FloorRail: View {
    let floors: [FloorGroup]
    let activeFloor: Int
    let routeFloors: Set<Int>
    let only: Set<Int>?
    let navigating: Bool
    let lang: Lang
    let onFloor: (Int) -> Void
    @State private var expanded = false

    var body: some View {
        let order = floors.indices.filter { only?.contains($0) ?? true }.sorted { floors[$0].zM > floors[$1].zM }
        let showCompact = navigating && !expanded && floors.indices.contains(activeFloor)
        Group {
            if showCompact {
                let current = floors[activeFloor]
                Button { expanded = true } label: {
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
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .padding(4)
                .material(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
                .accessibilityLabel("\(Str.floor.get(lang)) \(current.shortName) · \(Str.expandFloors.get(lang))")
                .accessibilityIdentifier("floor.chip")
            } else {
                VStack(spacing: 0) {
                    ForEach(order, id: \.self) { index in
                        FloorButton(
                            name: floors[index].shortName,
                            active: index == activeFloor,
                            onRoute: routeFloors.contains(index),
                            lang: lang,
                            action: {
                                onFloor(index)
                                if navigating { expanded = false }
                            }
                        )
                    }
                }
                .padding(4)
                .material(RoundedRectangle(cornerRadius: SnRadius.rail, style: .continuous))
                .accessibilityElement(children: .contain)
                .accessibilityLabel(Str.floors.get(lang))
            }
        }
        .onChange(of: navigating) { _, _ in
            expanded = false
        }
    }
}

private struct FloorButton: View {
    let name: String
    let active: Bool
    let onRoute: Bool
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
                .overlay(alignment: .trailing) {
                    if onRoute {
                        Capsule()
                            .fill(active ? SnColor.surface : SnColor.route)
                            .frame(width: 3, height: 18)
                            .padding(.trailing, 3)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("\(Str.floor.get(lang)) \(name)")
        .accessibilityValue(onRoute ? Str.onRoute.get(lang) : "")
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier("floor.\(name)")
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
