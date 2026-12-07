import Foundation

enum LockerBaySize: String, CaseIterable {
    case small = "S"
    case medium = "M"
    case large = "L"

    var code: String { rawValue }

    var label: L10n {
        switch self {
        case .small: return L10n("小型", "Small", zhHant: "小型", zhHans: "小型", ko: "소형")
        case .medium: return L10n("中型", "Medium", zhHant: "中型", zhHans: "中型", ko: "중형")
        case .large: return L10n("大型", "Large", zhHant: "大型", zhHans: "大型", ko: "대형")
        }
    }
}

/// Simulated availability. Produced by debug builds only, and always shown under `LockerBaysContent.demoData`.
enum DemoAvailability: CaseIterable {
    case available
    case few
    case full

    var label: L10n {
        switch self {
        case .available: return L10n("空きあり", "Available", zhHant: "有空位", zhHans: "有空位", ko: "이용 가능")
        case .few: return L10n("残りわずか", "Few left", zhHant: "所剩不多", zhHans: "所剩不多", ko: "잔여 적음")
        case .full: return L10n("空きなし", "Full", zhHant: "已滿", zhHans: "已满", ko: "만실")
        }
    }
}

/// One size the bank has: its bay count, and in debug builds a simulated availability.
struct LockerBayRow: Hashable {
    var size: LockerBaySize
    var bays: Int
    var demoAvailability: DemoAvailability?
}

struct LockerBaysBlock: Hashable {
    var rows: [LockerBayRow]
    var total: Int
}

/// The Place Detail locker block. Bay counts are package facts; the package carries no
/// availability, so a release build shows none. Labels live here rather than in
/// `i18n/strings.json`, five languages each.
enum LockerBaysContent {
    static let title = L10n("ロッカー台数", "Locker bays", zhHant: "寄物櫃組數", zhHans: "寄存柜组数", ko: "물품보관함 수")
    static let demoData = L10n("デモデータ", "Demo data", zhHant: "示範資料", zhHans: "演示数据", ko: "데모 데이터")

    static func bays(_ count: Int, lang: Lang) -> String {
        switch lang {
        case .ja: return "\(count)台"
        case .en: return count == 1 ? "1 bay" : "\(count) bays"
        case .zhHant: return "\(count) 組"
        case .zhHans: return "\(count) 组"
        case .ko: return "\(count)대"
        }
    }

    static func totalBays(_ count: Int, lang: Lang) -> String {
        switch lang {
        case .ja: return "合計 \(count)台"
        case .en: return count == 1 ? "1 bay in total" : "\(count) bays in total"
        case .zhHant: return "共 \(count) 組"
        case .zhHans: return "共 \(count) 组"
        case .ko: return "총 \(count)대"
        }
    }

    /// Nil when the POI has no bays. Sizes without a bay are left out.
    static func block(for poi: Poi, isDebugBuild: Bool = AboutContent.isCurrentBuildDebug) -> LockerBaysBlock? {
        guard let bays = poi.lockerBays, bays.total > 0 else { return nil }
        let counts: [(LockerBaySize, Int)] = [(.small, bays.small), (.medium, bays.medium), (.large, bays.large)]
        let rows = counts.filter { $0.1 > 0 }.map { size, count in
            LockerBayRow(size: size, bays: count, demoAvailability: demoAvailability(poiId: poi.poiId, size: size, isDebugBuild: isDebugBuild))
        }
        return LockerBaysBlock(rows: rows, total: bays.total)
    }

    /// Stable per POI and size (FNV-1a), so a demo shows the same state every time.
    /// A release build compiles no generator at all.
    private static func demoAvailability(poiId: String, size: LockerBaySize, isDebugBuild: Bool) -> DemoAvailability? {
        #if DEBUG
        guard isDebugBuild else { return nil }
        var hash: UInt32 = 0x811C_9DC5
        for byte in "\(poiId):\(size.code)".utf8 {
            hash = (hash ^ UInt32(byte)) &* 0x0100_0193
        }
        return DemoAvailability.allCases[Int(hash % UInt32(DemoAvailability.allCases.count))]
        #else
        return nil
        #endif
    }
}
