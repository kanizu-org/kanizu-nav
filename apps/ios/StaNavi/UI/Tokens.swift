import SwiftUI

/// Sta.Navi design tokens, the same values as `apps/web/src/styles/tokens.css`
/// ("sunlit paper") and the Android shell's `ui/Tokens.kt`.
enum SnColor {
    static let paper = Color(hex: 0xF4F4F0)
    static let paperDeep = Color(hex: 0xE8E7E1)
    static let surface = Color(hex: 0xFFFFFF)
    static let surfaceSunken = Color(hex: 0xF3F3EF)
    static let fill = Color(hex: 0x767680, alpha: 0x1F)
    static let fillPress = Color(hex: 0x767680, alpha: 0x38)

    static let ink = Color(hex: 0x15181C)
    static let ink2 = Color(hex: 0x454B54)
    static let ink3 = Color(hex: 0x68707A)
    static let ink4 = Color(hex: 0xA4AAB2)
    static let hairline = Color(hex: 0x15181C, alpha: 0x1F)
    static let onAccent = Color(hex: 0xFFFFFF)

    static let brand = Color(hex: 0x0F6D72)
    static let brandInk = Color(hex: 0x0B565A)
    static let brandSoft = Color(hex: 0xE0F1F2)
    static let route = Color(hex: 0x1A73E8)
    static let dest = Color(hex: 0xE0452B)
    static let routeSoft = Color(hex: 0xE6F0FD)
    static let stepfreeSoft = Color(hex: 0xE2F3E8)
    static let stepfreeInk = Color(hex: 0x126B34)
    static let ok = Color(hex: 0x17803F)
    static let warn = Color(hex: 0x8F4B00)
    static let warnSoft = Color(hex: 0xFFF2D3)
    static let danger = Color(hex: 0xC8321F)
    static let dangerSoft = Color(hex: 0xFCE9E6)
    static let dangerInk = Color(hex: 0x7C1D12)
    static let star = Color(hex: 0xE2A400)
    static let starSoft = Color(hex: 0xFFF5D6)
}

/// `--sn-text-*` as Dynamic Type text styles, so every size follows the
/// reader's setting: three weights only — regular reads, medium labels, bold leads.
enum SnText {
    static let display = Font.title2.weight(.bold)
    static let title = Font.title3.weight(.bold)
    static let headline = Font.headline
    static let body = Font.subheadline
    static let callout = Font.subheadline.weight(.medium)
    static let caption = Font.caption.weight(.medium)
    static let micro = Font.caption2.weight(.bold)
    /// Signage data — floor codes, minutes, metres — set tight and tabular.
    static let sign = Font.subheadline.weight(.bold).monospacedDigit()
}

enum SnSpace {
    static let s1: CGFloat = 4
    static let s2: CGFloat = 8
    static let s3: CGFloat = 12
    static let s4: CGFloat = 16
    static let s6: CGFloat = 24
    /// Minimum touch target.
    static let hit: CGFloat = 44
}

enum SnRadius {
    static let xs: CGFloat = 6
    static let sm: CGFloat = 10
    static let md: CGFloat = 14
    static let lg: CGFloat = 20
    static let sheet: CGFloat = 26
    static let rail: CGFloat = 18
}

extension Color {
    init(hex: UInt32, alpha: UInt32 = 0xFF) {
        self.init(
            .sRGB,
            red: Double((hex >> 16) & 0xFF) / 255,
            green: Double((hex >> 8) & 0xFF) / 255,
            blue: Double(hex & 0xFF) / 255,
            opacity: Double(alpha) / 255
        )
    }
}
