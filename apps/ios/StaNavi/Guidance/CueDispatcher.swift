import Foundation

struct CueAction: Equatable {
    let speak: Bool
    let text: String
    let lang: String
    let haptic: String?
}

enum VoicePreference: String, CaseIterable {
    case off, alerts, full, auto
}

final class CueDispatcher {
    private var seen = Set<Int64>()

    func reset() {
        seen.removeAll()
    }

    func dispatch(
        cues: [NavCue],
        progressM: Double,
        voiceMode: String,
        voicePref: VoicePreference,
        isHeadphones: Bool
    ) -> [CueAction] {
        let effectiveMode = Self.resolveVoiceMode(voiceMode, pref: voicePref, isHeadphones: isHeadphones)
        var actions: [CueAction] = []

        for cue in cues {
            guard seen.insert(cue.cueSeq).inserted else { continue }
            if let exp = cue.expiresAtM, progressM > exp { continue }

            let shouldSpeak: Bool
            switch effectiveMode {
            case "mute": shouldSpeak = false
            case "alerts": shouldSpeak = cue.voiceLevel == "alerts"
            case "full": shouldSpeak = true
            default: shouldSpeak = false
            }

            let hasContent = shouldSpeak && cue.spoken != nil
            actions.append(CueAction(
                speak: hasContent,
                text: cue.spoken?.text ?? "",
                lang: cue.spoken?.lang ?? "ja",
                haptic: cue.haptic
            ))
        }

        return actions
    }

    static func resolveVoiceMode(_ rustMode: String, pref: VoicePreference, isHeadphones: Bool) -> String {
        switch pref {
        case .off: return "mute"
        case .alerts: return "alerts"
        case .full: return "full"
        case .auto: return isHeadphones ? "alerts" : "mute"
        }
    }

    static let bcp47Map: [String: String] = [
        "ja": "ja-JP",
        "en": "en-US",
        "zh-Hant": "zh-TW",
        "zh-Hans": "zh-CN",
        "ko": "ko-KR",
    ]

    static func voiceLocale(_ lang: String) -> String {
        bcp47Map[lang] ?? lang
    }
}
