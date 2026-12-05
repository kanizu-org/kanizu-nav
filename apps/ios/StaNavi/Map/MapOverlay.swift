import SwiftUI
import UIKit

/// What the library leaves to the platform (ADR-02): label text and the
/// position dot, drawn with the system's text stack where the latest frame
/// put them. Hidden from VoiceOver: the same places are reachable through
/// search and the sheets.
struct MapOverlay: View {
    let frames: FrameStore
    let catalog: [LabelInfo]
    let lang: Lang
    @Environment(\.dynamicTypeSize) private var typeSize

    var body: some View {
        // Read here, not inside the Canvas closure, so the overlay redraws when a new frame lands.
        let frame = frames.frame
        let scale = labelScale
        Canvas { context, size in
            guard let frame else { return }
            for label in frame.labels.reversed() {
                guard label.labelId >= 0, label.labelId < catalog.count,
                      let name = catalog[label.labelId].name?.get(lang), !name.isBlank else { continue }
                draw(label, name, scale: scale, in: &context)
            }
            if let position = frame.position {
                drawPosition(position, in: &context, size: size)
            }
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    /// Map labels follow Dynamic Type, but no further than half again their size: the map stays legible.
    private var labelScale: CGFloat {
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(typeSize))
        return min(UIFontMetrics(forTextStyle: .caption1).scaledValue(for: 1, compatibleWith: traits), 1.5)
    }

    private func font(_ label: MapFrame.LabelAnchor, scale: CGFloat) -> Font {
        let size: CGFloat
        let weight: Font.Weight
        if label.floorTag {
            size = 12
            weight = .bold
        } else if label.selected || label.tier == 0 {
            size = 13
            weight = .bold
        } else if label.tier == 1 {
            size = 12
            weight = .medium
        } else {
            size = 11.5
            weight = .medium
        }
        return Font.system(size: size * scale, weight: weight)
    }

    private func draw(_ label: MapFrame.LabelAnchor, _ name: String, scale: CGFloat, in context: inout GraphicsContext) {
        let at = CGPoint(x: label.x, y: label.y)
        let font = self.font(label, scale: scale)
        if label.floorTag {
            let text = context.resolve(Text(name).font(font).foregroundStyle(SnColor.onAccent))
            let size = text.measure(in: CGSize(width: 400, height: 100))
            let tag = CGRect(x: at.x - size.width / 2 - 8, y: at.y - size.height / 2 - 3, width: size.width + 16, height: size.height + 6)
            context.fill(Path(roundedRect: tag, cornerRadius: 6), with: .color(SnColor.ink))
            context.draw(text, at: at)
            return
        }
        let ink = label.selected ? SnColor.brandInk : label.tier == 0 ? SnColor.ink : SnColor.ink2
        // A paper halo keeps the name legible over any slab colour: the name in paper, nudged 1.5 pt round all eight ways.
        let halo = context.resolve(Text(name).font(font).foregroundStyle(SnColor.paper))
        for (dx, dy) in MapOverlay.halo {
            context.draw(halo, at: CGPoint(x: at.x + dx * 1.5, y: at.y + dy * 1.5))
        }
        context.draw(context.resolve(Text(name).font(font).foregroundStyle(ink)), at: at)
    }

    private static let halo: [(CGFloat, CGFloat)] = [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)]

    /// The you-are-here puck: accuracy disc, white ring, route-blue dot, and a heading cone when there is one.
    private func drawPosition(_ p: MapFrame.PositionAnchor, in context: inout GraphicsContext, size: CGSize) {
        let c = CGPoint(x: p.x, y: p.y)
        let alpha = p.floorShown ? 1.0 : 0.4
        let accuracy = min(p.accuracyRadius, max(size.width, size.height))
        if accuracy > 14 {
            context.fill(circle(c, accuracy), with: .color(SnColor.route.opacity(0.14 * alpha)))
        }
        if let heading = p.headingScreenRad {
            var cone = Path()
            cone.move(to: c)
            cone.addLine(to: CGPoint(x: c.x - 14, y: c.y - 30))
            cone.addLine(to: CGPoint(x: c.x + 14, y: c.y - 30))
            cone.closeSubpath()
            let turn = CGAffineTransform(translationX: c.x, y: c.y).rotated(by: heading).translatedBy(x: -c.x, y: -c.y)
            context.fill(cone.applying(turn), with: .color(SnColor.route.opacity(0.28 * alpha)))
        }
        context.fill(circle(CGPoint(x: c.x, y: c.y + 1), 11.5), with: .color(SnColor.ink.opacity(0.18 * alpha)))
        context.fill(circle(c, 10), with: .color(SnColor.surface.opacity(alpha)))
        context.fill(circle(c, 7), with: .color(SnColor.route.opacity(alpha)))
    }

    private func circle(_ centre: CGPoint, _ radius: CGFloat) -> Path {
        Path(ellipseIn: CGRect(x: centre.x - radius, y: centre.y - radius, width: radius * 2, height: radius * 2))
    }
}
