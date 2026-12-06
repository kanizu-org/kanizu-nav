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

    /// Collapsed floor progression such as "1F → B2F", or nil when no known floor names exist.
    static func floorSpan(_ levelIds: [String], floorName: (String?) -> String) -> String? {
        var names: [String] = []
        for id in levelIds {
            let short = floorName(id).trimmingCharacters(in: .whitespacesAndNewlines)
            if short.isEmpty || short == "—" { continue }
            if names.last != short { names.append(short) }
        }
        return names.isEmpty ? nil : names.joined(separator: " → ")
    }

    /// Gate passage note when a route crosses one or more ticket gates; nil when zero.
    static func gateNote(_ gates: Int, _ lang: Lang) -> String? {
        guard gates > 0 else { return nil }
        if gates == 1 { return lang == .ja ? "改札通過" : "1 ticket gate" }
        return lang == .ja ? "改札 \(gates)か所" : "\(gates) ticket gates"
    }

    /// Preview summary line: floors, walking time, distance, and optional gate note.
    static func routeSummary(_ plan: RoutePlan, floorName: (String?) -> String, _ lang: Lang) -> String {
        let summary = plan.guidance?.summary
        let levelIds: [String]
        if let ids = summary?.levelIds, !ids.isEmpty {
            levelIds = ids
        } else {
            levelIds = plan.guidance?.steps.compactMap(\.levelId) ?? []
        }
        let durationS = summary?.durationS ?? plan.durationS
        let distanceM = summary?.distanceM ?? plan.distanceM
        let gates = summary?.gates ?? 0
        return [
            floorSpan(levelIds, floorName: floorName),
            minutes(durationS, lang),
            metres(distanceM),
            gateNote(gates, lang),
        ].compactMap { $0 }.joined(separator: " · ")
    }
}
