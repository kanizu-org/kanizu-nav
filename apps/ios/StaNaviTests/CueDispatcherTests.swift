import XCTest
@testable import StaNavi

final class CueDispatcherTests: XCTestCase {

    private func makeCue(
        seq: Int64,
        kind: String = "act",
        haptic: String? = "double",
        spoken: BannerText? = nil,
        voiceLevel: String = "alerts",
        expiresAtM: Double? = nil
    ) -> NavCue {
        NavCue(
            cueSeq: seq,
            kind: kind,
            haptic: haptic,
            spoken: spoken ?? BannerText(text: "Cue \(seq)", lang: "ja"),
            voiceLevel: voiceLevel,
            expiresAtM: expiresAtM,
            timestampMs: Int64(Date().timeIntervalSince1970 * 1000)
        )
    }

    func testDedupByCueSeq() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 1)
        let r1 = d.dispatch(cues: [cue], progressM: 0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r1.count, 1)
        let r2 = d.dispatch(cues: [cue], progressM: 0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r2.count, 0, "duplicate cue_seq should be suppressed")
    }

    func testExpiresAtMDropsStale() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 10, expiresAtM: 50.0)
        let r = d.dispatch(cues: [cue], progressM: 60.0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 0, "expired cue should be dropped")
    }

    func testNonExpiredCuePasses() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 11, expiresAtM: 100.0)
        let r = d.dispatch(cues: [cue], progressM: 50.0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertTrue(r[0].speak)
    }

    func testMuteVoiceNoSpeech() {
        let d = CueDispatcher()
        let r = d.dispatch(cues: [makeCue(seq: 20)], progressM: 0, voiceMode: "mute", voicePref: .off, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "muted should not speak")
    }

    func testFullLevelCueSuppressedInAlerts() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 30, voiceLevel: "full")
        let r = d.dispatch(cues: [cue], progressM: 0, voiceMode: "alerts", voicePref: .alerts, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "full-level cue should be suppressed in alerts mode")
    }

    func testAlertCuePassesInAlertsMode() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 31, voiceLevel: "alerts")
        let r = d.dispatch(cues: [cue], progressM: 0, voiceMode: "alerts", voicePref: .alerts, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertTrue(r[0].speak)
    }

    func testPrefOffOverridesRustFull() {
        let d = CueDispatcher()
        let r = d.dispatch(cues: [makeCue(seq: 40)], progressM: 0, voiceMode: "full", voicePref: .off, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "pref=off should mute even if Rust says full")
    }

    func testAutoSpeakerMutes() {
        XCTAssertEqual("mute", CueDispatcher.resolveVoiceMode("full", pref: .auto, isHeadphones: false))
    }

    func testAutoHeadphonesAlerts() {
        XCTAssertEqual("alerts", CueDispatcher.resolveVoiceMode("full", pref: .auto, isHeadphones: true))
    }

    func testNoSpokenNoSpeech() {
        let d = CueDispatcher()
        let cue = NavCue(cueSeq: 50, kind: "act", haptic: "double", spoken: nil, voiceLevel: "alerts")
        let r = d.dispatch(cues: [cue], progressM: 0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "no spoken text -> no speech")
    }

    func testResetClearsSeen() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 60)
        _ = d.dispatch(cues: [cue], progressM: 0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        d.reset()
        let r = d.dispatch(cues: [cue], progressM: 0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1, "after reset, same cue_seq should fire again")
        XCTAssertTrue(r[0].speak)
    }

    func testStepFreeBlockedPassesInAlerts() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 70, kind: "step_free_blocked", haptic: "step_free_blocked", voiceLevel: "alerts")
        let r = d.dispatch(cues: [cue], progressM: 0, voiceMode: "alerts", voicePref: .alerts, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertTrue(r[0].speak)
        XCTAssertEqual("step_free_blocked", r[0].haptic)
    }

    func testBcp47LocaleMapping() {
        XCTAssertEqual("ja-JP", CueDispatcher.voiceLocale("ja"))
        XCTAssertEqual("en-US", CueDispatcher.voiceLocale("en"))
        XCTAssertEqual("zh-TW", CueDispatcher.voiceLocale("zh-Hant"))
        XCTAssertEqual("zh-CN", CueDispatcher.voiceLocale("zh-Hans"))
        XCTAssertEqual("ko-KR", CueDispatcher.voiceLocale("ko"))
    }

    func testPrepareTickHapticIncluded() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 80, kind: "prepare", haptic: "tick")
        let r = d.dispatch(cues: [cue], progressM: 0, voiceMode: "full", voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertEqual("tick", r[0].haptic)
    }
}
