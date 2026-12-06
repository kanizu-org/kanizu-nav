import CoreGraphics

/// Fades map labels in and out over `fadeS`. The library reports the labels
/// on show in each frame; one that comes or goes (decluttering, a floor tag
/// held while it crosses another) would otherwise pop. One that goes fades
/// out where it was last placed, under the labels on show.
struct LabelFader {
    static let fadeS = 0.15

    /// The last frame's labels, those fading out included, with their opacity.
    private var shown: [MapFrame.LabelAnchor] = []

    /// A label is part way in or out: keep drawing frames.
    var isFading: Bool { shown.contains { $0.alpha < 1 } }

    /// This frame's `labels`, `dt` seconds after the last, with their opacity, followed by those fading out.
    mutating func update(_ labels: [MapFrame.LabelAnchor], dt: Double) -> [MapFrame.LabelAnchor] {
        let step = CGFloat(dt.isFinite ? max(dt, 0) / LabelFader.fadeS : 0)
        var before = Dictionary(shown.map { ($0.labelId, $0.alpha) }, uniquingKeysWith: { first, _ in first })
        var next = labels.map { label -> MapFrame.LabelAnchor in
            var label = label
            label.alpha = min((before.removeValue(forKey: label.labelId) ?? 0) + step, 1)
            return label
        }
        for var gone in shown {
            guard before.removeValue(forKey: gone.labelId) != nil else { continue }
            gone.alpha -= step
            if gone.alpha > 0 { next.append(gone) }
        }
        shown = next
        return next
    }

    mutating func reset() {
        shown = []
    }
}
