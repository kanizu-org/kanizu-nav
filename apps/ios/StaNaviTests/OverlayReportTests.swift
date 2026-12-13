import XCTest
@testable import StaNavi

/// An offline overlay applied mid-trip can replan the route (a detour) or withdraw it (ADR-05:
/// no step-free way is left). Core's `overlay.apply` report is the only reply that carries the
/// trip's one-shot `route_updated` or `step_free_blocked` cue: the next fix or tick clears it.
/// The controller follows that report, once, and only while it is about the route on show.
final class OverlayReportTests: XCTestCase {
    private var session: FakeSession!
    private var suiteName: String!
    private var defaults: UserDefaults!
    private var events: [String] = []
    private var elevatorBGuidanceJSON: String { guidanceJSON.replacingOccurrences(of: "Turn right, walk 40 m", with: "Take elevator B") }

    override func setUpWithError() throws {
        try super.setUpWithError()
        session = FakeSession()
        events = []
        suiteName = "OverlayReportTests.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
    }

    override func tearDownWithError() throws {
        defaults.removePersistentDomain(forName: suiteName)
        try super.tearDownWithError()
    }

    private func makeController(voice: VoicePreference = .alerts, haptics: Bool = true, screenReader: Bool = false) throws -> StationController {
        defaults.set(voice.rawValue, forKey: "knz.voicePref")
        defaults.set(haptics, forKey: "knz.hapticsEnabled")
        let controller = StationController(
            session: session,
            defaults: defaults,
            onSpeak: { [unowned self] text, _ in events.append("speak:\(text)") },
            onCancelSpeech: { [unowned self] in events.append("cancel") },
            onHaptic: { [unowned self] kind in events.append("haptic:\(kind)") },
            isScreenReaderActive: { screenReader },
            onAnnounce: { [unowned self] text, _, priority in events.append("announce:\(priority):\(text)") }
        )
        controller.map = FakeMap()
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )
        return controller
    }

    /// A step-free trip on route revision 1, walked a little; nothing said or felt yet.
    private func stepFreeTrip(_ controller: StationController) throws -> StationController {
        controller.directions(to: controller.state.pois.first { $0.poiId == "poi-cafe" }!, profile: .stepFree)
        session.navStartJSON = #"{"nav":null,"route_revision":1}"#
        controller.startNav()
        session.navStartJSON = nil
        controller.scrubDemoProgress(20)
        XCTAssertEqual(controller.state.phase.navigation?.routeRevision, 1)
        events = []
        return controller
    }

    private func navJSON(seq: Int64, phase: String, cues: String, prompt: String = "") -> String {
        #"{"seq":\#(seq),"fence":{"package_generation":1,"overlay_revision":2},"mode":"live","phase":\#(phase),"confidence":"high","banner":{"glyph":"warning","approximate":false,"primary":{"text":"x","lang":"en"},"tone":"attention","anchors":[null,null]},"hud":{"remaining_m":0.0,"remaining_s":0.0,"progress":0.0,"floor_changes_left":0,"strip":[],"strip_at":0.0}\#(prompt),"cues":[\#(cues)],"step_index":0,"step_count":0,"progress_m":0.0,"locale":"en","voice":"alerts"}"#
    }

    private let blockedPhase = #"{"kind":"blocked","step_free":true}"#
    private let stepFreeCue = #"{"cue_seq":40,"kind":"step_free_blocked","haptic":"step_free_blocked","spoken":{"text":"Step-free route is blocked","lang":"en"},"voice_level":"alerts","timestamp_ms":1}"#
    private let routeUpdatedCue = #"{"cue_seq":41,"kind":"route_updated","haptic":"tick","spoken":{"text":"Route updated","lang":"en"},"voice_level":"alerts","timestamp_ms":1}"#

    private func blockedReport(_ revision: Int64, seq: Int64 = 900) -> String {
        let nav = navJSON(seq: seq, phase: blockedPhase, cues: stepFreeCue, prompt: #","prompt":{"kind":"step_free_blocked"}"#)
        return #"{"applied":true,"changed":true,"fence":{"package_generation":1,"overlay_revision":2},"nav":\#(nav),"outcome":"step_free_blocked_by_outage","refusal":null,"route_revision":\#(revision),"guidance":null}"#
    }

    private func detourReport(_ revision: Int64, seq: Int64 = 900) -> String {
        let nav = navJSON(seq: seq, phase: #"{"kind":"guiding","maneuver":1,"stage":"cruise"}"#, cues: routeUpdatedCue)
        return #"{"applied":true,"changed":true,"fence":{"package_generation":1,"overlay_revision":2},"nav":\#(nav),"outcome":"route","guidance":\#(elevatorBGuidanceJSON),"route_revision":\#(revision)}"#
    }

    /// The core withdrew the route at `revision`: what `nav.guidance` answers from then on.
    private func coreWithdrew(_ revision: Int64) {
        session.navGuidanceJSON = #"{"guidance":null,"route_revision":\#(revision)}"#
    }

    private var alerts: [String] { events.filter { $0 != "cancel" } }

    func testAnOverlayThatBlocksTheTripPulsesAndSpeaksTheStepFreeAlertAfterSilencingTheOldRoute() throws {
        let controller = try stepFreeTrip(makeController())
        let destination = try XCTUnwrap(controller.state.phase.navigation).destination
        coreWithdrew(5)

        controller.applyOverlayReport(blockedReport(5))

        let navigation = try XCTUnwrap(controller.state.phase.navigation)
        XCTAssertEqual(alerts, ["haptic:step_free_blocked", "speak:Step-free route is blocked"])
        let cancel = try XCTUnwrap(events.firstIndex(of: "cancel"), "stale speech is cancelled")
        XCTAssertLessThan(cancel, try XCTUnwrap(events.firstIndex(of: "speak:Step-free route is blocked")), "before the alert")
        XCTAssertNil(navigation.plan.guidance, "no steps of the withdrawn route")
        XCTAssertEqual(navigation.routeRevision, 5)
        XCTAssertEqual(navigation.nav?.phase.isBlocked, true)
        XCTAssertEqual(navigation.nav?.prompt?.kind, "step_free_blocked")
        XCTAssertEqual(navigation.destination, destination, "the trip stays open on its destination")
    }

    func testAnOverlayDetourAdoptsTheNewRouteAndSaysRouteUpdatedAfterSilencingTheOldOne() throws {
        let controller = try stepFreeTrip(makeController())

        controller.applyOverlayReport(detourReport(3))

        let navigation = try XCTUnwrap(controller.state.phase.navigation)
        XCTAssertEqual(navigation.plan.guidance?.steps[2].instruction.en, "Take elevator B")
        XCTAssertEqual(navigation.routeRevision, 3)
        XCTAssertEqual(navigation.profile, .stepFree)
        XCTAssertEqual(events, ["cancel", "haptic:tick", "speak:Route updated"])
        XCTAssertEqual(session.count("nav.guidance"), 0)
    }

    func testTheAlertIsGivenOnceWhateverReadsTheTripNext() throws {
        let controller = try stepFreeTrip(makeController())
        coreWithdrew(5)
        controller.applyOverlayReport(blockedReport(5))
        let given = alerts.count

        // The same report again, a heartbeat and a fix on the now-blocked trip.
        controller.applyOverlayReport(blockedReport(5))
        session.navStateOverrideJSON = navJSON(seq: 901, phase: blockedPhase, cues: "")
        session.navTickExtraJSON = #","route_revision":5"#
        controller.tick(1)
        controller.navStepNext()

        XCTAssertEqual(given, 2)
        XCTAssertEqual(alerts.count, given)
    }

    func testAReportOvertakenByALaterRouteIsDropped() throws {
        let controller = try stepFreeTrip(makeController())
        // A fix read first that the route moved on to revision 4.
        session.navGuidanceJSON = #"{"guidance":\#(elevatorBGuidanceJSON),"route_revision":4}"#
        session.scrubExtraJSON = #","route_revision":4"#
        controller.navStepNext()
        XCTAssertEqual(controller.state.phase.navigation?.routeRevision, 4)
        events = []
        let navBefore = controller.state.phase.navigation?.nav

        controller.applyOverlayReport(blockedReport(3))

        XCTAssertEqual(events, [])
        XCTAssertEqual(controller.state.phase.navigation?.plan.guidance?.steps[2].instruction.en, "Take elevator B")
        XCTAssertEqual(controller.state.phase.navigation?.nav, navBefore)
    }

    func testAReportThatArrivesAfterAFixCaughtUpStillGivesItsAlertWithoutRollingTheTripBack() throws {
        let controller = try stepFreeTrip(makeController())
        // The fix after the overlay read the withdrawal before the overlay's own report arrived.
        coreWithdrew(5)
        session.navStateOverrideJSON = navJSON(seq: 950, phase: blockedPhase, cues: "")
        session.scrubExtraJSON = #","route_revision":5"#
        controller.navStepNext()
        XCTAssertEqual(controller.state.phase.navigation?.routeRevision, 5)
        events = []

        controller.applyOverlayReport(blockedReport(5, seq: 900))

        XCTAssertEqual(events, ["haptic:step_free_blocked", "speak:Step-free route is blocked"])
        XCTAssertEqual(controller.state.phase.navigation?.nav?.seq, 950, "the newer trip state stays")
    }

    func testTheAlertFollowsTheHapticsAndVoiceSettings() throws {
        let controller = try stepFreeTrip(makeController(voice: .off, haptics: false))
        coreWithdrew(5)

        controller.applyOverlayReport(blockedReport(5))

        XCTAssertEqual(alerts, [])
        XCTAssertNil(controller.state.phase.navigation?.plan.guidance)
    }

    func testAScreenReaderHearsTheAlertAssertivelyInsteadOfSpeech() throws {
        let controller = try stepFreeTrip(makeController(voice: .auto, screenReader: true))
        coreWithdrew(5)

        controller.applyOverlayReport(blockedReport(5))

        XCTAssertEqual(alerts, ["haptic:step_free_blocked", "announce:\(AnnouncePriority.assertive):Step-free route is blocked"])
    }

    func testADetourWithANewWarningAnnouncesItOnceBeforeTheRouteAlert() throws {
        let controller = try stepFreeTrip(makeController(voice: .auto, screenReader: true))
        session.widthUnverified = true

        controller.applyOverlayReport(detourReport(3))

        let announced = events.filter { $0.hasPrefix("announce:") }
        XCTAssertEqual(announced.count, 2)
        XCTAssertFalse(announced.first?.hasSuffix("Route updated") ?? true, "the warning describes the route adopted first")
        XCTAssertTrue(announced.last?.hasSuffix("Route updated") ?? false)
        XCTAssertEqual(controller.state.phase.navigation?.warnings.widthUnverified, true)

        // Reading the same route again announces nothing new.
        controller.applyOverlayReport(detourReport(3))
        controller.refreshRouteWarnings()
        XCTAssertEqual(events.filter { $0.hasPrefix("announce:") }, announced)
    }

    func testAReportThatLeftTheRouteAloneChangesNothing() throws {
        let controller = try stepFreeTrip(makeController())
        let before = try XCTUnwrap(controller.state.phase.navigation)

        controller.applyOverlayReport(#"{"applied":true,"changed":true,"fence":{"package_generation":1,"overlay_revision":2}}"#)

        XCTAssertEqual(events, [])
        XCTAssertEqual(controller.state.phase.navigation?.plan.guidance?.steps.count, before.plan.guidance?.steps.count)
        XCTAssertEqual(controller.state.phase.navigation?.routeRevision, before.routeRevision)
    }

    func testWithoutATripAReportIsIgnored() throws {
        let controller = try makeController()
        events = []
        let calls = session.calls.count

        controller.applyOverlayReport(blockedReport(5))

        XCTAssertEqual(events, [])
        XCTAssertEqual(session.calls.count, calls)
        XCTAssertNil(controller.state.phase.navigation)
    }
}
