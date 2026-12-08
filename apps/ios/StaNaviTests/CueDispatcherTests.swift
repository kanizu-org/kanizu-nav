import AVFoundation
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
        let r1 = d.dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r1.count, 1)
        let r2 = d.dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r2.count, 0, "duplicate cue_seq should be suppressed")
    }

    func testExpiresAtMDropsStale() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 10, expiresAtM: 50.0)
        let r = d.dispatch(cues: [cue], progressM: 60.0, voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 0, "expired cue should be dropped")
    }

    func testNonExpiredCuePasses() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 11, expiresAtM: 100.0)
        let r = d.dispatch(cues: [cue], progressM: 50.0, voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertTrue(r[0].speak)
    }

    func testMuteVoiceNoSpeech() {
        let d = CueDispatcher()
        let r = d.dispatch(cues: [makeCue(seq: 20)], progressM: 0, voicePref: .off, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "muted should not speak")
    }

    func testFullLevelCueSuppressedInAlerts() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 30, voiceLevel: "full")
        let r = d.dispatch(cues: [cue], progressM: 0, voicePref: .alerts, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "full-level cue should be suppressed in alerts mode")
    }

    func testAlertCuePassesInAlertsMode() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 31, voiceLevel: "alerts")
        let r = d.dispatch(cues: [cue], progressM: 0, voicePref: .alerts, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertTrue(r[0].speak)
    }

    func testAutoSpeakerMutes() {
        XCTAssertEqual("mute", CueDispatcher.resolveVoiceMode(pref: .auto, isHeadphones: false))
    }

    func testAutoHeadphonesAlerts() {
        XCTAssertEqual("alerts", CueDispatcher.resolveVoiceMode(pref: .auto, isHeadphones: true))
    }

    func testNoSpokenNoSpeech() {
        let d = CueDispatcher()
        let cue = NavCue(cueSeq: 50, kind: "act", haptic: "double", spoken: nil, voiceLevel: "alerts")
        let r = d.dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertFalse(r[0].speak, "no spoken text -> no speech")
    }

    func testResetClearsSeen() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 60)
        _ = d.dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false)
        d.reset()
        let r = d.dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false)
        XCTAssertEqual(r.count, 1, "after reset, same cue_seq should fire again")
        XCTAssertTrue(r[0].speak)
    }

    func testStepFreeBlockedPassesInAlerts() {
        let d = CueDispatcher()
        let cue = makeCue(seq: 70, kind: "step_free_blocked", haptic: "step_free_blocked", voiceLevel: "alerts")
        let r = d.dispatch(cues: [cue], progressM: 0, voicePref: .alerts, isHeadphones: false)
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

    func testPrepareHapticOffByDefaultAndTicksWhenEnabled() {
        // Real Rust knz-nav emits CueKind::Prepare with haptic = nil.
        let cue = makeCue(seq: 80, kind: "prepare", haptic: nil, voiceLevel: "full")

        let off = CueDispatcher().dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false, prepareTick: false)
        XCTAssertEqual(off.count, 1)
        XCTAssertNil(off[0].haptic, "Prepare should not tick when prepareTick is false")

        let on = CueDispatcher().dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false, prepareTick: true)
        XCTAssertEqual(on.count, 1)
        XCTAssertEqual("tick", on[0].haptic, "Prepare should emit light tick when prepareTick is true")
    }

    func testRouteUpdatedAlwaysKeepsTickWhenPrepareTickDisabled() {
        let cue = makeCue(seq: 81, kind: "route_updated", haptic: "tick", voiceLevel: "alerts")
        let r = CueDispatcher().dispatch(cues: [cue], progressM: 0, voicePref: .alerts, isHeadphones: false, prepareTick: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertEqual("tick", r[0].haptic, "RouteUpdated tick must NEVER be suppressed by prepareTick=false")
    }

    func testImminentKeepsTickWhenPrepareTickDisabled() {
        let cue = makeCue(seq: 82, kind: "imminent", haptic: "tick", voiceLevel: "full")
        let r = CueDispatcher().dispatch(cues: [cue], progressM: 0, voicePref: .full, isHeadphones: false, prepareTick: false)
        XCTAssertEqual(r.count, 1)
        XCTAssertEqual("tick", r[0].haptic)
    }

    func testVoiceFallbackChainAndGracefulSkipWhenMissing() {
        XCTAssertEqual(GuidanceSpeaker.voiceFallbackCandidates(for: "zh-Hant"), ["zh-TW", "zh-HK", "zh-Hant"])
        XCTAssertEqual(GuidanceSpeaker.voiceFallbackCandidates(for: "zh-Hans"), ["zh-CN", "zh-SG", "zh-Hans"])
        XCTAssertEqual(GuidanceSpeaker.voiceFallbackPrefixes(for: "zh-Hant"), ["zh-hant", "zh-tw", "zh-hk", "zh"])
        // When no matching voice exists for a script, resolveVoice skips gracefully (nil).
        let missing = GuidanceSpeaker.resolveVoice(for: "zh-Hant", availableVoices: [], exactLookup: { _ in nil })
        XCTAssertNil(missing)
    }

    func testScreenReaderModeTriggersOneAnnouncementPerCueAndZeroTTS() {
        let d = CueDispatcher()
        let urgentKinds = ["act", "off_route", "wrong_floor", "wrong_way", "wrong_stop", "arrived"]
        let politeKinds = ["prepare", "imminent", "route_updated"]
        var seq: Int64 = 500
        var cues: [NavCue] = []
        for kind in urgentKinds {
            cues.append(makeCue(seq: seq, kind: kind, voiceLevel: "alerts"))
            seq += 1
        }
        for kind in politeKinds {
            cues.append(makeCue(seq: seq, kind: kind, voiceLevel: "full"))
            seq += 1
        }

        let actions = d.dispatch(
            cues: cues,
            progressM: 0,
            voicePref: .auto,
            isHeadphones: false,
            prepareTick: false,
            screenReaderActive: true
        )

        XCTAssertEqual(actions.count, cues.count)
        XCTAssertEqual(actions.filter { $0.speak }.count, 0, "screen-reader mode must trigger 0 TTS calls")
        XCTAssertEqual(actions.filter { $0.announce != nil }.count, cues.count, "screen-reader mode must trigger 1 announcement per cue")
        for i in 0..<urgentKinds.count {
            XCTAssertEqual(actions[i].announce, .assertive)
        }
        for i in 0..<politeKinds.count {
            XCTAssertEqual(actions[urgentKinds.count + i].announce, .polite)
        }

        // Duplicate dispatch produces 0 additional announcements.
        let dup = d.dispatch(
            cues: cues,
            progressM: 0,
            voicePref: .auto,
            isHeadphones: false,
            prepareTick: false,
            screenReaderActive: true
        )
        XCTAssertTrue(dup.isEmpty)

        // Explicit mute (.off) produces 0 TTS and 0 announcements.
        let muted = CueDispatcher().dispatch(
            cues: [makeCue(seq: 600, kind: "act")],
            progressM: 0,
            voicePref: .off,
            isHeadphones: false,
            prepareTick: false,
            screenReaderActive: true
        )
        XCTAssertEqual(muted.count, 1)
        XCTAssertFalse(muted[0].speak)
        XCTAssertNil(muted[0].announce)
    }
}
