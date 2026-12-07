import UIKit

/// Byte-budgeted cache of rendered label bitmaps keyed by
/// `(packageGeneration, locale, theme, dpr)`, capped at 4 MiB.
final class LabelBitmapCache: @unchecked Sendable {
    struct Key: Hashable {
        let labelId: Int
        let degrade: UInt8
        let routeFloor: Bool
    }

    private let cache = NSCache<NSNumber, UIImage>()
    private var generation: UInt64 = 0
    private var theme: Int = 0
    private var locale: Int = 0
    private var dpr: Int = 0

    static let maxBytes = 4 * 1024 * 1024

    init() {
        cache.totalCostLimit = Self.maxBytes
    }

    func invalidateIfNeeded(generation: UInt64, theme: Int, locale: Int, dpr: Int) {
        if self.generation != generation || self.theme != theme || self.locale != locale || self.dpr != dpr {
            cache.removeAllObjects()
            self.generation = generation
            self.theme = theme
            self.locale = locale
            self.dpr = dpr
        }
    }

    func get(_ key: Key) -> UIImage? {
        let hash = NSNumber(value: key.hashValue)
        return cache.object(forKey: hash)
    }

    func set(_ key: Key, image: UIImage) {
        let hash = NSNumber(value: key.hashValue)
        let cost = image.cgImage.map { $0.bytesPerRow * $0.height } ?? 0
        cache.setObject(image, forKey: hash, cost: cost)
    }
}

/// Non-blue category dot palette: colours that never collide with the
/// `#1A73E8` / `#5B9BFF` route ribbon.
enum DotPalette {
    static let transit = UIColor(red: 0x19/255.0, green: 0x79/255.0, blue: 0x82/255.0, alpha: 1)
    static let facility = UIColor(red: 0x5A/255.0, green: 0x6B/255.0, blue: 0x78/255.0, alpha: 1)
    static let emergency = UIColor(red: 0xC8/255.0, green: 0x32/255.0, blue: 0x1F/255.0, alpha: 1)
    static let retail = UIColor(red: 0x8A/255.0, green: 0x6D/255.0, blue: 0x3B/255.0, alpha: 1)

    static func color(for category: String?) -> UIColor {
        switch category {
        case "exit", "gate", "platform", "elevator", "bus", "taxi":
            return transit
        case "restroom", "locker", "atm", "nursing_room", "waiting_room":
            return facility
        case "first_aid", "aed", "information":
            return emergency
        case "food", "shop":
            return retail
        default:
            return facility
        }
    }
}
