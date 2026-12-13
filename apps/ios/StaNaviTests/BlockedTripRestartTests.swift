import XCTest
@testable import StaNavi

/// A trip whose route the core withdrew (ADR-05, `blocked`) meets the route warnings and the
/// live restart: the warnings follow the route the core holds now, and live mode taking over a
/// blocked demo trip closes it to its preview and says why.
final class BlockedTripRestartTests: XCTestCase {
    private var session: FakeSession!
    private var map: FakeMap!
    private var suiteName: String!
    private var defaults: UserDefaults!

    override func setUpWithError() throws {
        try super.setUpWithError()
        session = FakeSession()
        map = FakeMap()
        suiteName = "BlockedTripRestartTests.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
    }

    override func tearDownWithError() throws {
        defaults.removePersistentDomain(forName: suiteName)
        try super.tearDownWithError()
    }

    private func blockedNavJSON(prompt: String) -> String {
        #"{"seq":90,"fence":{"package_generation":1,"overlay_revision":2},"mode":"demo","phase":{"kind":"blocked","step_free":\#(prompt == "step_free_blocked")},"confidence":"high","banner":{"glyph":"warning","approximate":false,"primary":{"text":"Ask station staff for assistance","lang":"en"},"tone":"attention","anchors":[null,null]},"hud":{"remaining_m":0.0,"remaining_s":0.0,"progress":0.0,"floor_changes_left":0,"strip":[],"strip_at":0.0},"prompt":{"kind":"\#(prompt)"},"cues":[],"step_index":0,"step_count":0,"progress_m":0.0,"locale":"en","voice":"mute"}"#
    }

    private func makeController() throws -> StationController {
        defaults.set(false, forKey: "knz.liveSensorsEnabled")
        let controller = StationController(session: session, defaults: defaults)
        controller.map = map
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )
        return controller
    }

    private func cafe(_ controller: StationController) -> Poi {
        controller.state.pois.first { $0.poiId == "poi-cafe" }!
    }

    /// A step-free demo trip walked to 20 m, on a route the core says crosses a stale overlay.
    private func demoTripWithWarnings() throws -> StationController {
        session.staleOverlay = true
        let controller = try makeController()
        controller.directions(to: cafe(controller), profile: .stepFree)
        controller.startNav()
        controller.scrubDemoProgress(20)
        XCTAssertEqual(controller.state.phase.navigation?.warnings.staleOverlay, true)
        return controller
    }

    /// The core blocked the trip on an overlay refresh this controller never read. The next demo
    /// scrub finds no route, and the controller catches up through `nav.tick`.
    private func blockOnNextFix(_ controller: StationController, prompt: String = "step_free_blocked") throws {
        session.navStateOverrideJSON = blockedNavJSON(prompt: prompt)
        session.navGuidanceJSON = #"{"guidance":null,"route_revision":5}"#
        session.navTickExtraJSON = #","route_revision":5"#
        // As the core: with the route withdrawn, `position.scrub`, `route.warnings` and `nav.start` find no route.
        session.noActiveRoute = true
        session.navStartErrorCode = "no_active_route"
        controller.scrubDemoProgress(25)
        let blocked = try XCTUnwrap(controller.state.phase.navigation)
        XCTAssertNil(blocked.plan.guidance)
        XCTAssertEqual(blocked.nav?.phase.isBlocked, true)
    }

    func testAWithdrawnRouteTakesItsWarningsWithIt() throws {
        let controller = try demoTripWithWarnings()
        try blockOnNextFix(controller)

        XCTAssertEqual(controller.state.phase.navigation?.warnings, RouteWarnings(), "no warning about a route that is no longer shown")
    }

    func testAReplacementCaughtUpOnAFixBringsItsOwnWarnings() throws {
        let controller = try demoTripWithWarnings()
        session.staleOverlay = false
        session.widthUnverified = true
        let elevatorB = guidanceJSON.replacingOccurrences(of: "Turn right, walk 40 m", with: "Take elevator B")
        session.navGuidanceJSON = #"{"guidance":\#(elevatorB),"route_revision":4}"#
        session.scrubExtraJSON = #","route_revision":4"#
        controller.scrubDemoProgress(25)

        let navigation = try XCTUnwrap(controller.state.phase.navigation)
        XCTAssertEqual(navigation.plan.guidance?.steps[2].instruction.en, "Take elevator B")
        XCTAssertEqual(navigation.warnings, RouteWarnings(staleOverlay: false, widthUnverified: true))
    }

    func testGoingLiveOnAStepFreeBlockedTripClosesItToThePreviewAndSaysWhy() throws {
        let controller = try demoTripWithWarnings()
        try blockOnNextFix(controller)
        let scrubs = session.count("position.scrub")
        controller.setLiveSensorsEnabled(true)

        XCTAssertNil(controller.state.phase.navigation)
        let preview = try XCTUnwrap(controller.state.phase.preview)
        XCTAssertEqual(preview.destination, .place(cafe(controller)))
        XCTAssertEqual(preview.profile, .stepFree)
        XCTAssertEqual(controller.state.toast?.text, Str.stepFreeBlockedNav)
        XCTAssertNil(controller.state.here, "the block was measured from a made-up position")
        XCTAssertEqual(session.count("position.scrub"), scrubs, "no made-up position in live mode")
    }

    func testGoingLiveOnATripWithNoRouteLeftClosesItToThePreviewAndSaysWhy() throws {
        let controller = try demoTripWithWarnings()
        try blockOnNextFix(controller, prompt: "no_route")
        controller.setLiveSensorsEnabled(true)

        XCTAssertNil(controller.state.phase.navigation)
        XCTAssertNotNil(controller.state.phase.preview)
        XCTAssertEqual(controller.state.toast?.text, Str.noRouteGeneric)
    }
}
