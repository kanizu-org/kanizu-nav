import SwiftUI

/// The shell's own markers, drawn where the latest frame projected them
/// (`KNZ_LABEL_MARKER` records): the selected point's pin, and the floor-change
/// bubbles of a route paged a storey at a time, which page it on when tapped.
/// Each stands on its anchor, as the core reserved its box. A marker the core
/// left out (under the chrome, on a storey not on show) is not here.
struct MarkerLayer: View {
    let frames: FrameStore
    let markers: [MapMarker]
    let catalog: [LabelInfo]
    let lang: Lang
    let onTap: (Int) -> Void
    let onResultPinTap: (Int) -> Void

    var body: some View {
        let anchors = frames.frame?.markers ?? []
        ZStack(alignment: .topLeading) {
            ForEach(anchors, id: \.key) { anchor in
                if anchor.markerClass == MapFrame.markerResultPin {
                    let info = (anchor.id >= 0 && anchor.id < catalog.count) ? catalog[anchor.id] : nil
                    ResultPinView(info: info, selected: anchor.selected, lang: lang) {
                        onResultPinTap(anchor.id)
                    }
                    .position(x: anchor.x, y: anchor.y - ResultPinView.height / 2)
                } else if let marker = markers.first(where: { $0.id == anchor.id }) {
                    // A frame drawn before the last set reached the map may still carry a marker since dropped.
                    switch marker.kind {
                    case .designatedPoint:
                        DesignatedPin()
                            .position(x: anchor.x, y: anchor.y - DesignatedPin.size.height / 2)
                            .allowsHitTesting(false)
                            .accessibilityLabel(Str.selectedPoint.get(lang))
                    case .transitionNext, .transitionBack:
                        FloorBubble(marker: marker, lang: lang) { onTap(marker.id) }
                            .position(x: anchor.x, y: anchor.y - FloorBubble.height / 2)
                    case .savedSpot:
                        SavedSpotPin(marker: marker, lang: lang) { onTap(marker.id) }
                            .position(x: anchor.x, y: anchor.y - SavedSpotPin.height / 2)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}

/// A search/category result pin standing on its anchor (`KNZ_MARKER_RESULT_PIN`, `[y-32, y]` box).
private struct ResultPinView: View {
    /// Tap target height; the pin circle stands at its foot on `anchor.y`, matching core's `[y-32, y]` box.
    static let height: CGFloat = SnSpace.hit
    let info: LabelInfo?
    let selected: Bool
    let lang: Lang
    let action: () -> Void

    var body: some View {
        let size: CGFloat = selected ? 34 : 28
        Button(action: action) {
            ZStack {
                Circle()
                    .fill(SnColor.surface)
                    .frame(width: size, height: size)
                    .shadow(color: SnColor.ink.opacity(selected ? 0.28 : 0.18), radius: selected ? 4 : 2.5, y: 1.5)
                StaNaviIcon(iconId: info?.stanaviIcon, category: info?.category, size: size - 4)
                Circle()
                    .stroke(selected ? SnColor.brand : SnColor.surface, lineWidth: selected ? 2.5 : 1.5)
                    .frame(width: size, height: size)
            }
            .frame(minWidth: SnSpace.hit)
            .frame(height: Self.height, alignment: .bottom)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(info?.name?.get(lang) ?? Str.searchResults.get(lang))
        .accessibilityIdentifier("marker.resultPin.\(info?.poiId ?? String(info?.labelId ?? 0))")
    }
}

/// A brand teardrop with a paper ring and eye; its tip is the spot.
private struct DesignatedPin: View {
    static let size = CGSize(width: 30, height: 40)

    var body: some View {
        ZStack {
            Teardrop().fill(SnColor.ink.opacity(0.22)).offset(y: 1.5)
            Teardrop().fill(SnColor.brand)
            Teardrop().stroke(SnColor.surface, lineWidth: 2)
            Circle()
                .fill(SnColor.surface)
                .frame(width: (Self.size.width / 2 - 2) * 0.76, height: (Self.size.width / 2 - 2) * 0.76)
                .position(x: Self.size.width / 2, y: Self.size.width / 2)
        }
        .frame(width: Self.size.width, height: Self.size.height)
    }
}

/// A circle head over a point: the tip's flanks leave the head at 141.5° and 38.5°
/// (screen angles, clockwise from +x).
private struct Teardrop: Shape {
    func path(in rect: CGRect) -> Path {
        let r = rect.width / 2 - 2
        let centre = CGPoint(x: rect.midX, y: rect.minY + r + 2)
        var path = Path()
        path.move(to: CGPoint(x: rect.midX, y: rect.maxY - 1))
        path.addLine(to: CGPoint(x: centre.x - r * 0.78, y: centre.y + r * 0.62))
        path.addArc(center: centre, radius: r, startAngle: .degrees(141.5), endAngle: .degrees(38.5), clockwise: false)
        path.closeSubpath()
        return path
    }
}

/// `→ B1F` where the route leaves the storey in view, `← 1F` where it arrived: a pill with a
/// tail onto the landing. Next is filled in the brand colour, back is quieter.
private struct FloorBubble: View {
    /// The tap target's: the 37 pt pill and tail stand at its foot, under a clear band that makes a
    /// finger-sized 44 pt target without making the pill itself any larger.
    static let height: CGFloat = 44
    let marker: MapMarker
    let lang: Lang
    let action: () -> Void

    var body: some View {
        let next = marker.kind == .transitionNext
        let floor = marker.floorName ?? ""
        let what = (next ? Str.nextFloor : Str.previousFloor).get(lang)
        Button(action: action) {
            VStack(spacing: 0) {
                Text(next ? "→ \(floor)" : "← \(floor)")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(next ? SnColor.onAccent : SnColor.brandInk)
                    .lineLimit(1)
                    .padding(.horizontal, 12)
                    .frame(minWidth: 56, minHeight: 30)
                    .background(next ? SnColor.brand : SnColor.surface, in: Capsule())
                    .overlay { if !next { Capsule().stroke(SnColor.brand, lineWidth: 1.5) } }
                    .shadow(color: SnColor.ink.opacity(0.18), radius: 3, y: 1)
                Tail().fill(SnColor.brand).frame(width: 12, height: 7)
            }
            .fixedSize()
            .frame(minWidth: 44)
            .frame(height: Self.height, alignment: .bottom)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(floor.isEmpty ? what : "\(what): \(floor)")
        .accessibilityIdentifier(next ? "marker.nextFloor" : "marker.previousFloor")
    }
}

private struct Tail: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: CGPoint(x: rect.minX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.midX, y: rect.maxY))
        path.closeSubpath()
        return path
    }
}

/// A golden star pin standing on its anchor (`KNZ_MARKER_SAVED_SPOT`, `[y-32, y]` box).
private struct SavedSpotPin: View {
    static let height: CGFloat = SnSpace.hit
    let marker: MapMarker
    let lang: Lang
    let action: () -> Void

    var body: some View {
        let label = marker.label.flatMap { $0.isBlank ? nil : $0 } ?? MySpotStrings.mySpots.get(lang)
        Button(action: action) {
            ZStack {
                Circle()
                    .fill(SnColor.star)
                    .frame(width: 28, height: 28)
                    .shadow(color: SnColor.ink.opacity(0.24), radius: 3, y: 1.5)
                Image(systemName: "star.fill")
                    .font(.system(size: 13, weight: .bold))
                    .foregroundStyle(SnColor.onAccent)
                    .accessibilityHidden(true)
                Circle()
                    .stroke(SnColor.surface, lineWidth: 2)
                    .frame(width: 28, height: 28)
            }
            .frame(minWidth: SnSpace.hit)
            .frame(height: Self.height, alignment: .bottom)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .accessibilityIdentifier("marker.savedSpot.\(marker.spotId ?? String(marker.id))")
    }
}
