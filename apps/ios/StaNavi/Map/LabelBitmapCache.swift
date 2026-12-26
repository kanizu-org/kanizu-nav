import CoreGraphics
import UIKit

/// Deterministic, strictly byte-budgeted LRU cache of rendered label bitmaps keyed by
/// `(packageGeneration, locale, theme, dpr)` and per-label
/// `(labelId, degrade, routeFloor, selected, fontScale, hasLogo)`, capped at 4 MiB.
@MainActor
final class LabelBitmapCache {
    struct Key: Hashable {
        let labelId: Int
        let degrade: UInt8
        let routeFloor: Bool
        let selected: Bool
        let fontScale: CGFloat
        let hasLogo: Bool

        init(
            labelId: Int,
            degrade: UInt8,
            routeFloor: Bool,
            selected: Bool,
            fontScale: CGFloat,
            hasLogo: Bool = false
        ) {
            self.labelId = labelId
            self.degrade = degrade
            self.routeFloor = routeFloor
            self.selected = selected
            self.fontScale = fontScale
            self.hasLogo = hasLogo
        }
    }

    private final class Node {
        let key: Key
        var image: UIImage
        var bytes: Int
        weak var prev: Node?
        var next: Node?

        init(key: Key, image: UIImage, bytes: Int) {
            self.key = key
            self.image = image
            self.bytes = bytes
        }
    }

    nonisolated static let maxBytes = 4 * 1024 * 1024

    let maxBytes: Int
    private var entries: [Key: Node] = [:]
    private var head: Node? // Most recently used
    private var tail: Node? // Least recently used
    private(set) var totalBytes: Int = 0

    private var generation: UInt64 = 0
    private var theme: Int = -1
    private var locale: Int = -1
    private var dpr: Int = -1

    var count: Int { entries.count }

    nonisolated init(maxBytes: Int = LabelBitmapCache.maxBytes) {
        self.maxBytes = max(maxBytes, 0)
    }

    /// Computes a strictly positive byte cost for `image`, even when `cgImage == nil`
    /// (e.g. `CIImage`-backed images).
    nonisolated static func byteCost(of image: UIImage) -> Int {
        if let cg = image.cgImage, cg.bytesPerRow > 0, cg.height > 0 {
            return cg.bytesPerRow * cg.height
        }
        let scale = max(image.scale, 1)
        let w = max(Int(ceil(image.size.width * scale)), 1)
        let h = max(Int(ceil(image.size.height * scale)), 1)
        return w * h * 4
    }

    func invalidateIfNeeded(generation: UInt64, theme: Int, locale: Int, dpr: Int) {
        if self.generation != generation || self.theme != theme || self.locale != locale || self.dpr != dpr {
            clear()
            self.generation = generation
            self.theme = theme
            self.locale = locale
            self.dpr = dpr
        }
    }

    func get(_ key: Key) -> UIImage? {
        guard let node = entries[key] else { return nil }
        moveToHead(node)
        return node.image
    }

    func set(_ key: Key, image: UIImage) {
        let cost = Self.byteCost(of: image)
        if let existing = entries.removeValue(forKey: key) {
            unlink(existing)
            totalBytes -= existing.bytes
        }
        guard cost <= maxBytes else { return }
        while totalBytes + cost > maxBytes, let lru = tail {
            entries.removeValue(forKey: lru.key)
            unlink(lru)
            totalBytes -= lru.bytes
        }
        let node = Node(key: key, image: image, bytes: cost)
        entries[key] = node
        insertAtHead(node)
        totalBytes += cost
    }

    func clear() {
        var cur = head
        while let node = cur {
            cur = node.next
            node.prev = nil
            node.next = nil
        }
        head = nil
        tail = nil
        entries.removeAll(keepingCapacity: false)
        totalBytes = 0
    }

    private func insertAtHead(_ node: Node) {
        node.prev = nil
        node.next = head
        head?.prev = node
        head = node
        if tail == nil {
            tail = node
        }
    }

    private func unlink(_ node: Node) {
        let prev = node.prev
        let next = node.next
        if let prev {
            prev.next = next
        } else {
            head = next
        }
        if let next {
            next.prev = prev
        } else {
            tail = prev
        }
        node.prev = nil
        node.next = nil
    }

    private func moveToHead(_ node: Node) {
        guard head !== node else { return }
        unlink(node)
        insertAtHead(node)
    }
}

/// Non-blue category dot palette: colours that never collide with the
/// `#1A73E8` / `#5B9BFF` route ribbon.
enum DotPalette {
    static let transit = UIColor(red: 0x19 / 255.0, green: 0x79 / 255.0, blue: 0x82 / 255.0, alpha: 1)
    static let facility = UIColor(red: 0x5A / 255.0, green: 0x6B / 255.0, blue: 0x78 / 255.0, alpha: 1)
    static let emergency = UIColor(red: 0xC8 / 255.0, green: 0x32 / 255.0, blue: 0x1F / 255.0, alpha: 1)
    static let retail = UIColor(red: 0x8A / 255.0, green: 0x6D / 255.0, blue: 0x3B / 255.0, alpha: 1)

    static func color(for category: String?) -> UIColor {
        switch category {
        case "exit", "gate", "platform", "elevator", "escalator", "stairs", "ticketing", "bus", "taxi", "information":
            return transit
        case "restroom", "locker", "atm", "nursing_room", "waiting_room":
            return facility
        case "first_aid", "aed":
            return emergency
        case "food", "shop":
            return retail
        default:
            return facility
        }
    }
}
