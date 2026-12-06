import SwiftUI

/// Renders a canonical Sta.Navi pictogram from `Assets.xcassets` (`stanavi_<stem>`).
struct StaNaviIcon: View {
    let iconId: String?
    var category: String? = nil
    var size: CGFloat = 24

    var body: some View {
        Image(Self.assetName(iconId: iconId, category: category))
            .resizable()
            .interpolation(.high)
            .scaledToFit()
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }

    private static let knownStems: Set<String> = [
        "aed", "atm", "baby", "battery", "beacon", "bus", "clinic", "gate",
        "information", "locker", "lost", "other", "parking", "police", "shop",
        "smoking", "taxi", "ticket", "toilet", "waiting_room", "wifi",
        "elevator", "elevator_down", "elevator_up", "escalator", "slope", "stair",
    ]

    static func assetName(iconId: String?, category: String? = nil) -> String {
        if let raw = iconId, !raw.isBlank {
            let trimmed = raw
                .replacingOccurrences(of: "poi_default_", with: "")
                .replacingOccurrences(of: "map_floor_access_", with: "")
                .replacingOccurrences(of: "stanavi_", with: "")
            if knownStems.contains(trimmed) {
                return "stanavi_\(trimmed)"
            }
        }
        return "stanavi_\(stemForCategory(category))"
    }

    private static func stemForCategory(_ category: String?) -> String {
        switch category?.lowercased() {
        case "restroom", "toilet": return "toilet"
        case "locker", "coinlocker": return "locker"
        case "ticket_office", "reserved_seat", "ticketing": return "ticket"
        case "atm": return "atm"
        case "souvenir_bento", "convenience", "cafe", "takeout", "shop", "retail", "food", "restaurant": return "shop"
        case "elevator": return "elevator"
        case "escalator": return "escalator"
        case "stairs", "stair": return "stair"
        case "gate", "faregate": return "gate"
        case "info", "information": return "information"
        case "firstaid", "clinic": return "clinic"
        case "exit", "entrance", "platform": return "gate"
        default: return "other"
        }
    }
}
