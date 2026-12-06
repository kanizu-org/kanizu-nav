import Foundation

/// Numbers as the web prototype prints them (`domain/format.ts`, `NavSheet.tsx`).
enum Format {
    static func metres(_ m: Double) -> String {
        m < 1000 ? "\(max(0, Int(m.rounded()))) m" : String(format: "%.1f km", m / 1000)
    }

    /// Whole minutes, at least one; under a minute is "< 1 min".
    static func minutes(_ s: Double, _ lang: Lang) -> String {
        if s < 60 { return lang == .ja ? "1分未満" : "< 1 min" }
        let m = max(1, Int((s / 60).rounded()))
        return lang == .ja ? "\(m)分" : "\(m) min"
    }

    /// The HUD's lead line: "残り 3分" / "3 min".
    static func remaining(_ s: Double, _ lang: Lang) -> String {
        if s < 60 { return minutes(s, lang) }
        return lang == .ja ? "残り \(minutes(s, lang))" : minutes(s, lang)
    }

    /// "12:34 着" / "arrive 12:34", `remainingS` from `nowMs`.
    static func arrival(nowMs: Int64, remainingS: Double, _ lang: Lang, calendar: Calendar = .current) -> String {
        let remainingMs = remainingS.isFinite ? Int64(remainingS * 1000) : 0
        let date = Date(timeIntervalSince1970: Double(nowMs + remainingMs) / 1000)
        let parts = calendar.dateComponents([.hour, .minute], from: date)
        let hhmm = String(format: "%d:%02d", parts.hour ?? 0, parts.minute ?? 0)
        return lang == .ja ? "\(hhmm) 着" : "arrive \(hhmm)"
    }
}
