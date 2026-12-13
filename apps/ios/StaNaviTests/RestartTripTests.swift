import XCTest
@testable import StaNavi

/// A `nav.start` on a trip already open (live mode taking over a demo trip, a replay, an Undo)
/// follows what the core answers: the trip goes on on the guidance the core replanned, or it
/// closes to its preview when the core found no route or could not start one.
final class RestartTripTests: XCTestCase {
    private var session: FakeSession!
    private var map: FakeMap!
    private var suiteName: String!
    private var defaults: UserDefaults!
    private let refusedJSON = #"{"nav":null,"outcome":"step_free_blocked_by_outage","refusal":{},"route_revision":2}"#
    private var elevatorBGuidanceJSON: String { guidanceJSON.replacingOccurrences(of: "Turn right, walk 40 m", with: "Take elevator B") }

    override func setUpWithError() throws {
        try super.setUpWithError()
        session = FakeSession()
        map = FakeMap()
        suiteName = "RestartTripTests.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
    }

    override func tearDownWithError() throws {
        defaults.removePersistentDomain(forName: suiteName)
        try super.tearDownWithError()
    }

    private func makeController(live: Bool) throws -> StationController {
        defaults.set(live, forKey: "knz.liveSensorsEnabled")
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

    /// A step-free demo trip walked to 50 m, on a made-up fix.
    private func demoTripWalkedHalfway() throws -> StationController {
        let controller = try makeController(live: false)
        controller.directions(to: cafe(controller), profile: .stepFree)
        controller.startNav()
        controller.scrubDemoProgress(50)
        return controller
    }

    private func assertClosedToPreview(_ controller: StationController, file: StaticString = #filePath, line: UInt = #line) throws {
        XCTAssertNil(controller.state.phase.navigation, "no trip is left open on guidance the core no longer follows", file: file, line: line)
        let preview = try XCTUnwrap(controller.state.phase.preview, file: file, line: line)
        XCTAssertEqual(preview.destination, .place(cafe(controller)), file: file, line: line)
        XCTAssertEqual(preview.profile, .stepFree, file: file, line: line)
    }

    // MARK: Demo to live

    func testGoingLiveOnATripTheCoreNowRefusesClosesItToThePreview() throws {
        let controller = try demoTripWalkedHalfway()
        let scrubs = session.count("position.scrub")
        session.navStartJSON = refusedJSON
        controller.setLiveSensorsEnabled(true)

        try assertClosedToPreview(controller)
        XCTAssertEqual(controller.state.toast?.text, Str.stepFreeBlockedNav)
        XCTAssertEqual(controller.state.phase.preview?.needsOrigin, true, "the live traveller has no fix yet: the preview asks for one")
        XCTAssertNil(controller.state.here)
        XCTAssertEqual(session.count("position.scrub"), scrubs, "no made-up position in live mode")
    }

    func testGoingLiveWhenTheCoreCannotStartTheTripClosesItToThePreview() throws {
        let controller = try demoTripWalkedHalfway()
        session.navStartErrorCode = "no_active_route"
        controller.setLiveSensorsEnabled(true)

        try assertClosedToPreview(controller)
        XCTAssertNil(controller.state.here)
    }

    func testGoingLiveOnATripTheCoreReplannedFollowsTheNewGuidanceAndItsWarnings() throws {
        let controller = try demoTripWalkedHalfway()
        let scrubs = session.count("position.scrub")
        XCTAssertEqual(controller.state.phase.navigation?.warnings.staleOverlay, false)
        session.staleOverlay = true
        session.navStartJSON = #"{"nav":null,"outcome":"route","guidance":\#(elevatorBGuidanceJSON),"route_revision":3}"#
        controller.setLiveSensorsEnabled(true)

        let navigation = try XCTUnwrap(controller.state.phase.navigation)
        XCTAssertEqual(navigation.plan.guidance?.steps[2].instruction.en, "Take elevator B")
        XCTAssertEqual(navigation.routeRevision, 3)
        XCTAssertEqual(navigation.profile, .stepFree)
        XCTAssertEqual(navigation.destination, .place(cafe(controller)))
        XCTAssertEqual(navigation.walk.progressM, 0, accuracy: 1e-9)
        XCTAssertFalse(navigation.walk.playing)
        let methods = session.calls.map(\.method)
        XCTAssertGreaterThan(
            methods.lastIndex(of: "route.warnings") ?? -1,
            methods.lastIndex(of: "nav.start") ?? -1,
            "warnings are read for the replacement route"
        )
        XCTAssertTrue(navigation.warnings.staleOverlay)
        XCTAssertNil(controller.state.here)
        XCTAssertEqual(session.count("position.scrub"), scrubs, "no made-up position in live mode")
    }

    // MARK: Replay and Undo

    private func liveTripArrived() throws -> StationController {
        let controller = try makeController(live: true)
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"#
        controller.armTeleport()
        controller.onMapTap(x: 10, y: 20)
        controller.directions(to: cafe(controller), profile: .stepFree)
        controller.startNav()
        controller.confirmArrival()
        XCTAssertEqual(controller.state.phase.navigation?.arrived, true)
        return controller
    }

    func testReplayingATripTheCoreNowRefusesClosesItToThePreview() throws {
        let controller = try liveTripArrived()
        session.navStartJSON = refusedJSON
        controller.setPlaying(true)

        try assertClosedToPreview(controller)
        XCTAssertEqual(controller.state.toast?.text, Str.stepFreeBlockedNav)
    }

    func testReplayingWhenTheCoreCannotStartTheTripClosesItToThePreview() throws {
        let controller = try liveTripArrived()
        session.navStartErrorCode = "no_active_route"
        controller.setPlaying(true)

        try assertClosedToPreview(controller)
    }

    func testUndoTheCoreRefusesToStartRestoresNoTrip() throws {
        let controller = try demoTripWalkedHalfway()
        controller.endNav()
        session.navStartJSON = refusedJSON
        controller.undoEndNav()

        XCTAssertNil(controller.state.phase.navigation)
        XCTAssertEqual(controller.state.toast?.text, Str.stepFreeBlockedNav)
        let last = session.calls.last { $0.method == "route.clear" || $0.method == "nav.start" }
        XCTAssertEqual(last?.method, "route.clear", "no route is left on the map")
    }

    func testUndoTheCoreCannotStartRestoresNoTrip() throws {
        let controller = try demoTripWalkedHalfway()
        controller.endNav()
        session.navStartErrorCode = "no_active_route"
        controller.undoEndNav()

        XCTAssertNil(controller.state.phase.navigation)
        XCTAssertEqual(controller.state.toast?.text, Str.noRouteGeneric)
    }

    func testAStartTheCoreCannotMakeStaysInThePreview() throws {
        let controller = try makeController(live: false)
        controller.directions(to: cafe(controller), profile: .stepFree)
        session.navStartErrorCode = "no_active_route"
        controller.startNav()

        try assertClosedToPreview(controller)
    }
}
