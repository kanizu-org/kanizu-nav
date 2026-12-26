import CoreGraphics
import CoreText
import SwiftUI
import UIKit

/// What the library leaves to the platform (ADR-02): cached haloed label
/// bitmaps, 4-level degradation cascade (Full / Name / Icon / Dot), 3D floor
/// tags with route-floor accent rings, and the position dot. Hidden from
/// VoiceOver: the same places are reachable through search and the sheets.
struct MapOverlay: View {
    let frames: FrameStore
    let catalog: [LabelInfo]
    let lang: Lang
    var relocatedSeq: Int = 0
    var externalBitmapCache: LabelBitmapCache? = nil
    var buildingLogos: [String: UIImage] = [:]
    @Environment(\.dynamicTypeSize) private var typeSize
    @Environment(\.displayScale) private var displayScale
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var ownedBitmapCache = LabelBitmapCache()
    /// When the puck last jumped to a corrected place; set only while its fade-in runs.
    @State private var relocatedAt: Date?

    private var bitmapCache: LabelBitmapCache {
        externalBitmapCache ?? ownedBitmapCache
    }

    private struct PreparedLabel {
        let label: MapFrame.LabelAnchor
        let degrade: UInt8
        let image: UIImage?
        let dotColor: Color
        let center: CGPoint
        let halfWidth: CGFloat
        let halfHeight: CGFloat
        let alpha: CGFloat
    }

    var body: some View {
        // Read frame and populate `@MainActor` `LabelBitmapCache` here before entering
        // the nonisolated `Canvas` renderer closure.
        let frame = frames.frame
        let scale = labelScale
        let prepared = prepareLabels(frame: frame, scale: scale)
        // One canvas for names and puck. The timeline ticks only while a relocated puck fades in.
        TimelineView(.animation(paused: relocatedAt == nil)) { timeline in
            let fade = relocateFade(at: timeline.date)
            Canvas { context, size in
                guard let frame else { return }
                // Only a puck that is drawn at full strength pushes names aside: not one off screen or on another storey.
                let dot: CGPoint? = frame.position.flatMap { p in p.onScreen && p.floorShown ? CGPoint(x: p.x, y: p.y) : nil }
                for item in prepared {
                    if let dot, !item.label.selected,
                       boxNearPoint(
                           center: item.center,
                           halfWidth: item.halfWidth,
                           halfHeight: item.halfHeight,
                           point: dot,
                           radius: MapOverlay.dotClearance
                       ) {
                        continue
                    }
                    var faded = context
                    faded.opacity = item.alpha
                    if !item.label.floorTag && item.degrade == MapFrame.degradeDot {
                        let dotR: CGFloat = 4
                        faded.fill(circle(item.center, dotR + 1.5), with: .color(SnColor.surface))
                        faded.fill(circle(item.center, dotR), with: .color(item.dotColor))
                    } else if let image = item.image {
                        let resolved = faded.resolve(Image(uiImage: image))
                        faded.draw(resolved, at: item.center)
                    }
                }
                if let position = frame.position {
                    drawPosition(position, fadeScale: fade, in: &context, size: size)
                }
            }
        }
        // Label Han glyphs in the reading language's regional forms.
        .environment(\.locale, lang.locale)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
        .onChange(of: relocatedSeq) { _, next in
            relocatedAt = next > 0 && !reduceMotion ? Date() : nil
        }
        .task(id: relocatedSeq) {
            // Stops the timeline once the fade is over; a newer relocation cancels this and runs its own.
            guard (try? await Task.sleep(for: .seconds(MapOverlay.relocateFadeS))) != nil else { return }
            relocatedAt = nil
        }
    }

    /// The relocated puck's strength: from a faint 0.15 up to full over `relocateFadeS`, easing out.
    private func relocateFade(at now: Date) -> Double {
        guard let relocatedAt else { return 1 }
        let t = min(max(now.timeIntervalSince(relocatedAt) / MapOverlay.relocateFadeS, 0), 1)
        let eased = 1 - (1 - t) * (1 - t)
        return 0.15 + 0.85 * eased
    }

    /// Map labels follow Dynamic Type, but no further than half again their size: the map stays legible.
    private var labelScale: CGFloat {
        let traits = UITraitCollection(preferredContentSizeCategory: UIContentSizeCategory(typeSize))
        return min(UIFontMetrics(forTextStyle: .caption1).scaledValue(for: 1, compatibleWith: traits), 1.5)
    }

    @MainActor
    private func prepareLabels(frame: MapFrame?, scale: CGFloat) -> [PreparedLabel] {
        guard let frame else { return [] }
        let themeKey = colorScheme == .dark ? 1 : 0
        let localeKey = Lang.allCases.firstIndex(of: lang) ?? 0
        let dprKey = Int((max(displayScale, 1) * 100).rounded())
        bitmapCache.invalidateIfNeeded(
            generation: frame.packageGeneration,
            theme: themeKey,
            locale: localeKey,
            dpr: dprKey
        )

        var out: [PreparedLabel] = []
        out.reserveCapacity(frame.labels.count)
        for label in frame.labels.reversed() {
            guard label.labelId >= 0, label.labelId < catalog.count else { continue }
            let info = catalog[label.labelId]
            let alpha = min(max(label.leaving ? label.alpha * MapOverlay.leavingAlphaScale : label.alpha, 0), 1)
            if alpha <= 0.005 { continue }

            let degrade = label.floorTag ? MapFrame.degradeFull : label.degradeLevel
            let at = CGPoint(x: label.x, y: label.y)
            let uiDot = DotPalette.color(for: info.category)

            if !label.floorTag && degrade == MapFrame.degradeDot {
                out.append(
                    PreparedLabel(
                        label: label,
                        degrade: degrade,
                        image: nil,
                        dotColor: Color(uiColor: uiDot),
                        center: at,
                        halfWidth: 5.5,
                        halfHeight: 5.5,
                        alpha: alpha
                    )
                )
                continue
            }

            let rawName = info.name?.get(lang)
            let name = (rawName != nil && !(rawName!.isBlank)) ? rawName! : ""
            if name.isEmpty && degrade != MapFrame.degradeIcon { continue }

            let logo: UIImage? = (info.isBuilding && !label.floorTag && degrade != MapFrame.degradeIcon)
                ? info.logo.flatMap { buildingLogos[$0] }
                : nil
            let key = LabelBitmapCache.Key(
                labelId: label.labelId,
                degrade: degrade,
                routeFloor: label.routeFloor,
                selected: label.selected,
                fontScale: scale,
                hasLogo: logo != nil
            )
            let image: UIImage
            if let cached = bitmapCache.get(key) {
                image = cached
            } else {
                let rendered = Self.rasterizeLabel(
                    label: label,
                    info: info,
                    name: name,
                    lang: lang,
                    degrade: degrade,
                    scale: scale,
                    displayScale: max(displayScale, 1),
                    logo: logo
                )
                bitmapCache.set(key, image: rendered)
                image = rendered
            }

            let center = info.isBuilding ? at : sideAdjustedCenter(anchor: at, size: image.size, label: label, degrade: degrade)
            out.append(
                PreparedLabel(
                    label: label,
                    degrade: degrade,
                    image: image,
                    dotColor: Color(uiColor: uiDot),
                    center: center,
                    halfWidth: image.size.width / 2,
                    halfHeight: image.size.height / 2,
                    alpha: alpha
                )
            )
        }
        return out
    }

    private func sideAdjustedCenter(anchor: CGPoint, size: CGSize, label: MapFrame.LabelAnchor, degrade: UInt8) -> CGPoint {
        if label.floorTag || degrade >= MapFrame.degradeIcon {
            return anchor
        }
        let anchorPad = min(size.width * 0.5, 14)
        let vPad = min(size.height * 0.5, 6)
        switch label.stickySide {
        case MapFrame.sideLeft:
            return CGPoint(x: anchor.x + anchorPad - size.width * 0.5, y: anchor.y)
        case MapFrame.sideTop:
            return CGPoint(x: anchor.x, y: anchor.y + vPad - size.height * 0.5)
        case MapFrame.sideBottom:
            return CGPoint(x: anchor.x, y: anchor.y - vPad + size.height * 0.5)
        default:
            return CGPoint(x: anchor.x - anchorPad + size.width * 0.5, y: anchor.y)
        }
    }

    private static func uiFont(_ label: MapFrame.LabelAnchor, scale: CGFloat) -> UIFont {
        let tier = label.stickyTier
        let size: CGFloat
        let weight: UIFont.Weight
        if label.floorTag {
            size = 12
            weight = .bold
        } else if label.selected || tier == 0 {
            size = 13
            weight = .bold
        } else if tier == 1 {
            size = 12
            weight = .medium
        } else {
            size = 11.5
            weight = .medium
        }
        return UIFont.systemFont(ofSize: size * scale, weight: weight)
    }

    @MainActor
    static func rasterizeLabel(
        label: MapFrame.LabelAnchor,
        info: LabelInfo,
        name: String,
        lang: Lang,
        degrade: UInt8,
        scale: CGFloat,
        displayScale: CGFloat,
        logo: UIImage? = nil
    ) -> UIImage {
        let format = UIGraphicsImageRendererFormat()
        format.scale = displayScale
        format.opaque = false

        if !label.floorTag && degrade == MapFrame.degradeIcon {
            let canvasSize = CGSize(width: 26, height: 26)
            let renderer = UIGraphicsImageRenderer(size: canvasSize, format: format)
            return renderer.image { _ in
                let center = CGPoint(x: 13, y: 13)
                let borderRect = CGRect(x: center.x - 12, y: center.y - 12, width: 24, height: 24)
                UIColor(SnColor.surface).setFill()
                UIBezierPath(ovalIn: borderRect).fill()

                let innerRect = CGRect(x: center.x - 10, y: center.y - 10, width: 20, height: 20)
                let fillColor = label.selected ? UIColor(SnColor.brand) : DotPalette.color(for: info.category)
                fillColor.setFill()
                UIBezierPath(ovalIn: innerRect).fill()

                let glyph = name.first.map { String($0).uppercased() } ?? "•"
                let glyphFont = UIFont.systemFont(ofSize: 11 * scale, weight: .bold)
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: glyphFont,
                    .foregroundColor: UIColor(SnColor.onAccent),
                    NSAttributedString.Key(rawValue: kCTLanguageAttributeName as String): lang.bcp47,
                ]
                let str = NSAttributedString(string: glyph, attributes: attrs)
                let strSize = str.size()
                str.draw(at: CGPoint(x: center.x - strSize.width / 2, y: center.y - strSize.height / 2))
            }
        }

        let tier = label.stickyTier
        let font = uiFont(label, scale: scale)
        let displayName: String
        if !label.floorTag && degrade == MapFrame.degradeName && name.count > 10 {
            displayName = String(name.prefix(9)).trimmingCharacters(in: .whitespaces) + "…"
        } else {
            displayName = name
        }

        let inkColor: UIColor
        if label.floorTag {
            inkColor = UIColor(SnColor.onAccent)
        } else if label.selected {
            inkColor = UIColor(SnColor.brandInk)
        } else if tier == 0 {
            inkColor = UIColor(SnColor.ink)
        } else {
            inkColor = UIColor(SnColor.ink2)
        }

        let langKey = NSAttributedString.Key(rawValue: kCTLanguageAttributeName as String)
        let fillAttrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: inkColor,
            langKey: lang.bcp47,
        ]
        let fillStr = NSAttributedString(string: displayName, attributes: fillAttrs)
        let textSize = fillStr.size()

        if label.floorTag {
            let ringExtra: CGFloat = label.routeFloor ? 2.5 : 0
            let padX: CGFloat = 8
            let padY: CGFloat = 3
            let canvasSize = CGSize(
                width: ceil(textSize.width + (padX + ringExtra) * 2),
                height: ceil(textSize.height + (padY + ringExtra) * 2)
            )
            let renderer = UIGraphicsImageRenderer(size: canvasSize, format: format)
            return renderer.image { _ in
                let plate = CGRect(
                    x: ringExtra,
                    y: ringExtra,
                    width: canvasSize.width - ringExtra * 2,
                    height: canvasSize.height - ringExtra * 2
                )
                UIColor(SnColor.ink).setFill()
                UIBezierPath(roundedRect: plate, cornerRadius: 6).fill()
                if label.routeFloor {
                    let ringRect = CGRect(x: 1, y: 1, width: canvasSize.width - 2, height: canvasSize.height - 2)
                    let ringPath = UIBezierPath(roundedRect: ringRect, cornerRadius: 7.5)
                    ringPath.lineWidth = 2
                    UIColor(SnColor.route).setStroke()
                    ringPath.stroke()
                }
                fillStr.draw(at: CGPoint(x: ringExtra + padX, y: ringExtra + padY))
            }
        }

        let haloPad: CGFloat = 3
        let poiDot = degrade == MapFrame.degradeFull && !info.isBuilding
        let hasLogo = info.isBuilding && logo != nil
        let sprite = BuildingLogoLayout.spriteLayout(
            textSize: textSize,
            haloPad: haloPad,
            poiDot: poiDot,
            hasLogo: hasLogo
        )
        let canvasSize = sprite.size
        let paperColor = UIColor(SnColor.paper)
        let haloAttrs: [NSAttributedString.Key: Any] = [
            .font: font,
            .foregroundColor: paperColor,
            .strokeColor: paperColor,
            .strokeWidth: 24.0,
            langKey: lang.bcp47,
        ]
        let haloStr = NSAttributedString(string: displayName, attributes: haloAttrs)

        let renderer = UIGraphicsImageRenderer(size: canvasSize, format: format)
        return renderer.image { ctx in
            let cg = ctx.cgContext
            cg.setLineJoin(.round)
            cg.setLineCap(.round)

            if hasLogo, let logo {
                let srcWidth = logo.cgImage.map { CGFloat($0.width) } ?? (logo.size.width * max(logo.scale, 1))
                let srcHeight = logo.cgImage.map { CGFloat($0.height) } ?? (logo.size.height * max(logo.scale, 1))
                let fit = BuildingLogoLayout.fitLogoBox(
                    naturalWidth: srcWidth,
                    naturalHeight: srcHeight,
                    box: sprite.logoBox
                )
                let logoRect = CGRect(
                    x: haloPad + fit.x,
                    y: (canvasSize.height - sprite.logoBox) * 0.5 + fit.y,
                    width: fit.width,
                    height: fit.height
                )
                logo.draw(in: logoRect)
            } else if poiDot {
                let dotCenter = CGPoint(x: haloPad + 4, y: canvasSize.height / 2)
                paperColor.setFill()
                UIBezierPath(
                    ovalIn: CGRect(x: dotCenter.x - 5, y: dotCenter.y - 5, width: 10, height: 10)
                ).fill()
                let dotColor = label.selected ? UIColor(SnColor.brand) : DotPalette.color(for: info.category)
                dotColor.setFill()
                UIBezierPath(
                    ovalIn: CGRect(x: dotCenter.x - 3.5, y: dotCenter.y - 3.5, width: 7, height: 7)
                ).fill()
            }

            let textOrigin = CGPoint(
                x: haloPad + sprite.lead,
                y: hasLogo ? (canvasSize.height - textSize.height) * 0.5 : haloPad
            )
            haloStr.draw(at: textOrigin)
            fillStr.draw(at: textOrigin)
        }
    }

    /// How long a relocated puck takes to fade back in, in seconds.
    static let relocateFadeS: Double = 0.32

    /// The puck's outer edge (its 11.5 pt shadow) plus a little air, in points.
    static let dotClearance: CGFloat = 15

    /// Opacity multiplier applied when a label carries `KNZ_LABEL_LEAVING`.
    private static let leavingAlphaScale: CGFloat = 0.45

    /// The you-are-here puck: accuracy disc, white ring, route-blue (or muted slate when stale) dot, and a heading cone when fresh.
    private func drawPosition(_ p: MapFrame.PositionAnchor, fadeScale: Double = 1.0, in context: inout GraphicsContext, size: CGSize) {
        let c = CGPoint(x: p.x, y: p.y)
        let alpha = (p.floorShown ? 1.0 : 0.4) * min(max(fadeScale, 0.0), 1.0)
        let tint = p.stale ? SnColor.ink3 : SnColor.route
        let accuracy = min(p.accuracyRadius, max(size.width, size.height))
        if accuracy > 14 {
            let halo = circle(c, accuracy)
            context.fill(halo, with: .color(tint.opacity(0.14 * alpha)))
            context.stroke(halo, with: .color(tint.opacity(0.28 * alpha)), lineWidth: 1)
        }
        if !p.stale, let heading = p.headingScreenRad {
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
        context.fill(circle(c, 7), with: .color(tint.opacity(alpha)))
    }

    private func circle(_ centre: CGPoint, _ radius: CGFloat) -> Path {
        Path(ellipseIn: CGRect(x: centre.x - radius, y: centre.y - radius, width: radius * 2, height: radius * 2))
    }
}

/// True when the box centred on `center` with half-extents `halfWidth` × `halfHeight`
/// comes within `radius` of `point`. Any one unit, as long as it is the same throughout.
func boxNearPoint(center: CGPoint, halfWidth: CGFloat, halfHeight: CGFloat, point: CGPoint, radius: CGFloat) -> Bool {
    let dx = max(abs(point.x - center.x) - halfWidth, 0)
    let dy = max(abs(point.y - center.y) - halfHeight, 0)
    return dx * dx + dy * dy < radius * radius
}
