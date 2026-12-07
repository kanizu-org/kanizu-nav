import SwiftUI

/// Visual mode of the live 3D cutaway Picture-in-Picture overlay (`PR-F19`).
enum CutawayPipMode: Equatable {
    case collapsed
    case expanded
    case minimized
}

/// Pure helpers for the cutaway PiP overlay (unit-tested independently of Metal).
enum CutawayPipHelpers {
    static let cornerRadiusPt: CGFloat = 14
    static let collapsedSize = CGSize(width: 148, height: 112)
    static let expandedSize = CGSize(width: 260, height: 200)
    static let pillHeight: CGFloat = 36

    /// Resolves the relative exit door side ("front" | "rear" | "left" | "right") from
    /// `DoorHint` or authored `(boardDoorDeg, exitDoorDeg)` compass bearings.
    static func resolveCabExitSide(
        doorExit: String?,
        boardDoorDeg: Double?,
        exitDoorDeg: Double?
    ) -> String? {
        if let doorExit, !doorExit.isBlank {
            return doorExit
        }
        guard let boardDoorDeg, let exitDoorDeg else { return nil }
        let raw = (exitDoorDeg - boardDoorDeg).truncatingRemainder(dividingBy: 360.0)
        let delta = raw < 0 ? raw + 360.0 : raw
        if delta < 45.0 || delta >= 315.0 {
            return "front"
        } else if delta >= 135.0 && delta <= 225.0 {
            return "rear"
        } else if delta > 45.0 && delta < 135.0 {
            return "right"
        } else {
            return "left"
        }
    }

    static func connectorIconId(kind: String, direction: String) -> String {
        switch kind {
        case "elevator":
            return direction == "down" ? "elevator_down" : "elevator_up"
        case "escalator":
            return "escalator"
        case "ramp":
            return "slope"
        default:
            return "stair"
        }
    }
}

/// Bottom-leading chrome overlay matching the GPU live 3D cutaway PiP rect (`PR-F19`).
///
/// - Collapsed: `148 × 112 pt`
/// - Expanded (tap to toggle): `260 × 200 pt`
/// - Minimized (swipe left/down or close button): `36 pt` pill (disables GPU pass)
/// - Reports its bounds to `map.set_obstacles` and its rect to `map.set_pip`.
/// - Draws an opaque fallback card while required 3D floors decode (`pipReady == false`).
/// - Shows an elevator cab stop strip + vector door diagram for elevator transitions.
struct CutawayPipOverlay: View {
    let transition: TransitionState?
    let pipReady: Bool
    let lang: Lang
    let onObstacle: (String, CGRect?) -> Void
    let onSetPip: (CGRect?, CGFloat, Bool, Int?) -> String?

    @State private var mode: CutawayPipMode = .collapsed
    @State private var lastTransitionKey: String?
    @State private var pipResponse: PipResponse?
    @State private var lastWindowFrame: CGRect?

    private var transitionKey: String? {
        transition.map { "\($0.transitionIndex):\($0.from.levelId):\($0.to.levelId)" }
    }

    var body: some View {
        Group {
            if let transition {
                let arrow = transition.direction == "down" ? "↓" : "↑"
                let routeLabel = "\(transition.from.shortName) → \(transition.to.shortName)"
                let iconId = CutawayPipHelpers.connectorIconId(kind: transition.kind, direction: transition.direction)

                if mode == .minimized {
                    minimizedPill(iconId: iconId, routeLabel: routeLabel, arrow: arrow)
                } else {
                    pipCard(transition: transition, iconId: iconId, routeLabel: routeLabel, arrow: arrow)
                }
            }
        }
        .onChange(of: transitionKey, initial: true) { _, next in
            if next != lastTransitionKey {
                lastTransitionKey = next
                if next != nil && mode == .minimized {
                    mode = .collapsed
                }
                if next == nil {
                    pipResponse = nil
                    lastWindowFrame = nil
                    onObstacle("pip", nil)
                    _ = onSetPip(nil, CutawayPipHelpers.cornerRadiusPt, false, nil)
                } else if let tr = transition, let frame = lastWindowFrame, mode != .minimized {
                    syncPip(frame: frame, expanded: mode == .expanded, transitionIndex: tr.transitionIndex)
                }
            }
        }
        .onChange(of: mode) { _, nextMode in
            if transition == nil || nextMode == .minimized {
                _ = onSetPip(nil, CutawayPipHelpers.cornerRadiusPt, false, nil)
            } else if let frame = lastWindowFrame, let tr = transition {
                syncPip(frame: frame, expanded: nextMode == .expanded, transitionIndex: tr.transitionIndex)
            }
        }
        .onDisappear {
            onObstacle("pip", nil)
            _ = onSetPip(nil, CutawayPipHelpers.cornerRadiusPt, false, nil)
        }
    }

    private func minimizedPill(iconId: String, routeLabel: String, arrow: String) -> some View {
        Button {
            mode = .collapsed
        } label: {
            HStack(spacing: 6) {
                StaNaviIcon(iconId: iconId, size: 16)
                Text(routeLabel)
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.ink)
                    .lineLimit(1)
                Text(arrow)
                    .font(SnText.caption)
                    .foregroundStyle(SnColor.route)
            }
            .padding(.horizontal, SnSpace.s3)
            .frame(height: CutawayPipHelpers.pillHeight)
            .material(Capsule())
            .overlay(Capsule().stroke(SnColor.hairline, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .reportRect { frame in
            onObstacle("pip", frame)
        }
        .accessibilityLabel("\(routeLabel) \(arrow)")
        .accessibilityIdentifier("pip.minimized")
    }

    private func pipCard(
        transition: TransitionState,
        iconId: String,
        routeLabel: String,
        arrow: String
    ) -> some View {
        let expanded = mode == .expanded
        let size = expanded ? CutawayPipHelpers.expandedSize : CutawayPipHelpers.collapsedSize
        let shape = RoundedRectangle(cornerRadius: CutawayPipHelpers.cornerRadiusPt, style: .continuous)
        let isElevator = transition.kind == "elevator"

        return ZStack(alignment: .topLeading) {
            if !pipReady {
                // Stage 0/1 fallback card while required 3D storeys decode: never a blank box.
                VStack(spacing: 4) {
                    StaNaviIcon(iconId: iconId, size: expanded ? 30 : 24)
                    Text("\(routeLabel) \(arrow)")
                        .font(expanded ? SnText.callout : SnText.caption)
                        .foregroundStyle(SnColor.ink)
                        .lineLimit(1)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .padding(SnSpace.s2)
                .background(.regularMaterial, in: shape)
            }

            VStack(spacing: 0) {
                HStack(spacing: 4) {
                    HStack(spacing: 4) {
                        StaNaviIcon(iconId: iconId, size: 12)
                        Text("\(routeLabel) \(arrow)")
                            .font(SnText.micro)
                            .foregroundStyle(Color.white)
                            .lineLimit(1)
                    }
                    .padding(.horizontal, 7)
                    .padding(.vertical, 2)
                    .background(SnColor.ink.opacity(0.72), in: Capsule())

                    Spacer(minLength: 4)

                    Button {
                        mode = .minimized
                    } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: 10, weight: .bold))
                            .foregroundStyle(Color.white)
                            .frame(width: 22, height: 22)
                            .background(SnColor.ink.opacity(0.65), in: Circle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(Str.close.get(lang))
                    .accessibilityIdentifier("pip.minimize")
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 5)

                Spacer(minLength: 0)

                if isElevator {
                    ElevatorPipFooter(
                        transition: transition,
                        pipResponse: pipResponse,
                        expanded: expanded,
                        lang: lang
                    )
                }
            }
        }
        .frame(width: size.width, height: size.height)
        .clipShape(shape)
        .overlay(
            shape.stroke(pipReady ? Color.white.opacity(0.25) : SnColor.hairline, lineWidth: 1)
        )
        .contentShape(shape)
        .reportRect { frame in
            lastWindowFrame = frame
            onObstacle("pip", frame)
            if let frame, mode != .minimized {
                syncPip(frame: frame, expanded: mode == .expanded, transitionIndex: transition.transitionIndex)
            } else {
                _ = onSetPip(nil, CutawayPipHelpers.cornerRadiusPt, false, nil)
            }
        }
        .onTapGesture {
            mode = expanded ? .collapsed : .expanded
        }
        .gesture(
            DragGesture(minimumDistance: 12)
                .onEnded { value in
                    if value.translation.width < -36 || value.translation.height > 36 {
                        mode = .minimized
                    }
                }
        )
        .accessibilityIdentifier("pip.frame")
    }

    private func syncPip(frame: CGRect, expanded: Bool, transitionIndex: Int) {
        if let reply = onSetPip(frame, CutawayPipHelpers.cornerRadiusPt, expanded, transitionIndex),
           let decoded = try? KnzJSON.decode(PipResponse.self, reply) {
            pipResponse = decoded
        }
    }
}

private struct ElevatorPipFooter: View {
    let transition: TransitionState
    let pipResponse: PipResponse?
    let expanded: Bool
    let lang: Lang

    private struct StopItem: Identifiable {
        let id: String
        let shortName: String
        let levelId: String
        let isStop: Bool
    }

    private var stops: [StopItem] {
        if let fromPip = pipResponse?.stops, !fromPip.isEmpty {
            return fromPip.enumerated().map { idx, stop in
                StopItem(id: "\(idx)-\(stop.levelId)", shortName: stop.shortName, levelId: stop.levelId, isStop: stop.isStop)
            }
        }
        return transition.stops.enumerated().map { idx, name in
            StopItem(id: "\(idx)-\(name)", shortName: name, levelId: name, isStop: true)
        }
    }

    private var exitSide: String? {
        CutawayPipHelpers.resolveCabExitSide(
            doorExit: transition.door?.exit,
            boardDoorDeg: pipResponse?.boardDoorDeg,
            exitDoorDeg: pipResponse?.exitDoorDeg
        )
    }

    private var doorLabel: String? {
        switch exitSide {
        case "front": return Str.doorFront.get(lang)
        case "rear": return Str.doorRear.get(lang)
        case "left": return Str.doorLeft.get(lang)
        case "right": return Str.doorRight.get(lang)
        default: return nil
        }
    }

    var body: some View {
        let maxVisible = expanded ? 6 : 4
        HStack(spacing: 4) {
            HStack(spacing: 3) {
                ForEach(Array(stops.prefix(maxVisible))) { item in
                    let isBoard = item.levelId == transition.from.levelId || item.shortName == transition.from.shortName
                    let isExit = item.levelId == transition.to.levelId || item.shortName == transition.to.shortName
                    let isObserved = item.levelId == transition.observedStop?.levelId || item.shortName == transition.observedStop?.shortName
                    let bg: Color = isExit ? SnColor.route : (isObserved ? SnColor.warn : (isBoard ? Color.white.opacity(0.28) : Color.clear))
                    let fg: Color = (isExit || isObserved) ? Color.white : (item.isStop ? Color.white.opacity(0.90) : Color.white.opacity(0.45))
                    Text(item.shortName)
                        .font(SnText.micro)
                        .foregroundStyle(fg)
                        .lineLimit(1)
                        .padding(.horizontal, 3)
                        .padding(.vertical, 1)
                        .background(bg, in: RoundedRectangle(cornerRadius: 4, style: .continuous))
                }
            }

            Spacer(minLength: 2)

            if let exitSide {
                HStack(spacing: 4) {
                    CabDoorDiagram(exitSide: exitSide)
                        .frame(width: 18, height: 18)
                    if expanded, let doorLabel {
                        Text(doorLabel)
                            .font(SnText.micro)
                            .foregroundStyle(Color.white)
                            .lineLimit(1)
                    }
                }
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(doorLabel ?? "")
            }
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 4)
        .frame(maxWidth: .infinity)
        .background(SnColor.ink.opacity(0.74))
        .accessibilityIdentifier("pip.elevator.strip")
    }
}

/// Minimal vector cab diagram showing boarding door (bottom, neutral) and exit door
/// (highlighted in route blue: front = same side, rear = opposite side, left/right = side).
private struct CabDoorDiagram: View {
    let exitSide: String

    var body: some View {
        Canvas { context, size in
            let pad = min(size.width, size.height) * 0.14
            let rect = CGRect(x: pad, y: pad, width: size.width - pad * 2, height: size.height - pad * 2)
            let box = Path(roundedRect: rect, cornerRadius: 3)
            context.stroke(box, with: .color(Color.white.opacity(0.72)), lineWidth: 1.5)

            let spanW = rect.width * 0.56
            let spanH = rect.height * 0.56
            let cx = size.width / 2
            let cy = size.height / 2

            // Entry door reference bar on bottom edge (boarding wall).
            var entryPath = Path()
            entryPath.move(to: CGPoint(x: cx - spanW / 2, y: rect.maxY))
            entryPath.addLine(to: CGPoint(x: cx + spanW / 2, y: rect.maxY))
            context.stroke(entryPath, with: .color(Color.white.opacity(0.55)), style: StrokeStyle(lineWidth: 2.4, lineCap: .round))

            // Exit door highlighted in bright route blue.
            var exitPath = Path()
            switch exitSide {
            case "front":
                exitPath.move(to: CGPoint(x: cx - spanW / 2, y: rect.maxY))
                exitPath.addLine(to: CGPoint(x: cx + spanW / 2, y: rect.maxY))
            case "rear":
                exitPath.move(to: CGPoint(x: cx - spanW / 2, y: rect.minY))
                exitPath.addLine(to: CGPoint(x: cx + spanW / 2, y: rect.minY))
            case "left":
                exitPath.move(to: CGPoint(x: rect.minX, y: cy - spanH / 2))
                exitPath.addLine(to: CGPoint(x: rect.minX, y: cy + spanH / 2))
            case "right":
                exitPath.move(to: CGPoint(x: rect.maxX, y: cy - spanH / 2))
                exitPath.addLine(to: CGPoint(x: rect.maxX, y: cy + spanH / 2))
            default:
                break
            }
            context.stroke(
                exitPath,
                with: .color(Color(hex: 0x5B9BFF)),
                style: StrokeStyle(lineWidth: 3.0, lineCap: .round)
            )
        }
    }
}
