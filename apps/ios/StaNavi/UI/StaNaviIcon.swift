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
        "toilet_man", "toilet_woman", "multipurpose_toilet", "midori_no_madoguchi",
        "elevator", "elevator_down", "elevator_up", "escalator", "slope", "stair",
    ]

    static func assetName(iconId: String?, category: String? = nil) -> String {
        for case let raw? in [iconId, category] {
            let token = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            var stem = String(token.split(separator: "/").last ?? "")
            if stem.hasSuffix(".svg") { stem.removeLast(4) }
            for prefix in ["marker_", "poi_default_", "map_facility_", "map_floor_access_", "stanavi_"] where stem.hasPrefix(prefix) {
                stem.removeFirst(prefix.count)
            }
            if knownStems.contains(stem) { return "stanavi_\(stem)" }
        }
        return "stanavi_\(stemForCategory(category))"
    }

    private static func stemForCategory(_ category: String?) -> String {
        switch category?.lowercased() {
        case "restroom": return "toilet"
        case "coinlocker": return "locker"
        case "ticket_office", "reserved_seat", "ticketing": return "ticket"
        case "souvenir_bento", "convenience", "cafe", "takeout", "retail", "food", "restaurant": return "shop"
        case "stairs": return "stair"
        case "info": return "information"
        case "firstaid", "first_aid": return "clinic"
        case "faregate", "exit", "entrance", "platform": return "gate"
        default: return "other"
        }
    }
}
