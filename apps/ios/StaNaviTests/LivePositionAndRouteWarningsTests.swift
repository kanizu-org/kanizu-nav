import XCTest
@testable import StaNavi

/// Live mode never takes the demo's made-up position as the traveller's, and every route shows
/// what it cannot vouch for: outage data that is not fresh, and widths it does not state.
final class LivePositionAndRouteWarningsTests: XCTestCase {
    private var session: FakeSession!
    private var map: FakeMap!
    private var suiteName: String!
    private var defaults: UserDefaults!
    private var screenReader = false
    private var announced: [String] = []

    override func setUpWithError() throws {
        try super.setUpWithError()
        session = FakeSession()
        map = FakeMap()
        suiteName = "LivePositionAndRouteWarningsTests.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        screenReader = false
        announced = []
    }

    override func tearDownWithError() throws {
        defaults.removePersistentDomain(forName: suiteName)
        try super.tearDownWithError()
    }

    private func makeController(live: Bool) throws -> StationController {
        defaults.set(live, forKey: "knz.liveSensorsEnabled")
        let controller = StationController(
            session: session,
            defaults: defaults,
            isScreenReaderActive: { [unowned self] in self.screenReader },
            onAnnounce: { [unowned self] text, _, _ in self.announced.append(text) }
        )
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

    /// A fix the traveller gives themselves: a pin dropped on the map.
    private func pinByHand(_ controller: StationController) {
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"#
        controller.armTeleport()
        controller.onMapTap(x: 10, y: 20)
    }

    // MARK: Live and demo positions

    func testLiveLoadLooksAtTheFirstExitWithoutPinningTheTraveller() throws {
        let controller = try makeController(live: true)
        XCTAssertEqual(controller.state.homePoiId, "poi-exit")
        XCTAssertEqual(session.count("position.pin"), 0)
        XCTAssertNil(controller.state.here)
        XCTAssertEqual(map.last("map.set_floor")?.string("level_id"), "level-1f")
        let fly = try XCTUnwrap(map.last("map.fly_to"))
        XCTAssertEqual(try XCTUnwrap(fly.double("east")), 0, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(fly.double("north")), 0, accuracy: 1e-9)
    }

    func testDemoLoadStillPutsTheDemoTravellerAtTheFirstExit() throws {
        let controller = try makeController(live: false)
        XCTAssertEqual(session.last("position.pin")?.object("at")?.string("poi_id"), "poi-exit")
        XCTAssertNotNil(controller.state.here)
    }

    func testLiveTripStartKeepsTheTravellersOwnFix() throws {
        let controller = try makeController(live: true)
        pinByHand(controller)
        let fix = try XCTUnwrap(controller.state.here)
        controller.directions(to: cafe(controller))
        controller.startNav()
        XCTAssertNotNil(controller.state.phase.navigation)
        XCTAssertEqual(session.count("position.scrub"), 0, "a live trip never moves the traveller to the route start")
        XCTAssertEqual(controller.state.here, fix)
        let from = try XCTUnwrap(session.last("route.plan")?.object("from"))
        XCTAssertEqual(try XCTUnwrap(from.double("x")), fix.xyz[0], accuracy: 1e-9)
    }

    func testDemoTripStartStillWalksFromTheRouteStart() throws {
        let controller = try makeController(live: false)
        controller.directions(to: cafe(controller))
        controller.startNav()
        XCTAssertEqual(session.count("position.scrub"), 1)
        XCTAssertEqual(session.last("position.scrub")?.double("progress_m"), 0)
    }

    func testTurningLiveOnForgetsTheDemoStartPointButKeepsAFixGivenByHand() throws {
        let demo = try makeController(live: false)
        XCTAssertNotNil(demo.state.here)
        demo.setLiveSensorsEnabled(true)
        XCTAssertNil(demo.state.here)
        XCTAssertEqual(session.count("position.reset"), 1)

        session = FakeSession()
        map = FakeMap()
        let pinned = try makeController(live: false)
        pinByHand(pinned)
        let fix = try XCTUnwrap(pinned.state.here)
        pinned.setLiveSensorsEnabled(true)
        XCTAssertEqual(pinned.state.here, fix)
        XCTAssertEqual(session.count("position.reset"), 0)
    }

    func testAnUnknownCurrentLocationAtEitherEndAsksForAFix() throws {
        let fresh = try makeController(live: true)
        fresh.directions(to: cafe(fresh))
        XCTAssertEqual(fresh.state.phase.preview?.needsOrigin, true)
        XCTAssertEqual(session.count("route.plan"), 0)

        session = FakeSession()
        map = FakeMap()
        let controller = try makeController(live: true)
        pinByHand(controller)
        controller.directions(to: cafe(controller))
        XCTAssertNotNil(controller.state.phase.preview?.selected)

        controller.clearPosition()
        XCTAssertEqual(controller.state.phase.preview?.needsOrigin, true)
        controller.swapEndpoints()
        let preview = try XCTUnwrap(controller.state.phase.preview)
        XCTAssertEqual(preview.destination, .currentLocation)
        XCTAssertTrue(preview.needsOrigin, "the destination is the current location, which is unknown")
        XCTAssertNil(preview.selected)
        let standIns = session.calls.filter { call in
            call.method == "route.plan" && (call.payload?.object("to")?.string("poi_id") == "poi-exit"
                || call.payload?.object("from")?.string("poi_id") == "poi-exit")
        }
        XCTAssertTrue(standIns.isEmpty, "no route is planned from or to the first exit in place of the traveller")
        controller.startNav()
        XCTAssertNil(controller.state.phase.navigation)
    }

    // MARK: Route warnings

    func testRouteWarningsDecodeAndDefaultToNone() throws {
        let plain = try KnzJSON.decode(RoutePlan.self, #"{"outcome":"route"}"#)
        XCTAssertEqual(plain.warnings, RouteWarnings())
        XCTAssertTrue(plain.warnings.isEmpty)
        let both = try KnzJSON.decode(RoutePlan.self, #"{"outcome":"route","stale_overlay_warning":true,"width_unverified":true}"#)
        XCTAssertEqual(both.warnings, RouteWarnings(staleOverlay: true, widthUnverified: true))
        XCTAssertEqual(both.warnings.texts, [Str.routeStaleOverlay, Str.routeWidthUnverified])
        let measured = try KnzJSON.decode(RouteWarnings.self, #"{"stale_overlay_warning":true,"width_unverified":false}"#)
        XCTAssertEqual(measured.texts, [Str.routeStaleOverlay])
        XCTAssertEqual(both.warnings.added(since: measured), [Str.routeWidthUnverified])
    }

    func testThePreviewAndTheTripCarryTheRoutesWarnings() throws {
        session.staleOverlay = true
        session.widthUnverified = true
        let controller = try makeController(live: false)
        controller.directions(to: cafe(controller))
        XCTAssertEqual(controller.state.phase.preview?.selected?.warnings, RouteWarnings(staleOverlay: true, widthUnverified: true))
        controller.startNav()
        XCTAssertEqual(controller.state.phase.navigation?.warnings, RouteWarnings(staleOverlay: true, widthUnverified: true))
    }

    func testAnOpenTripRefreshesItsWarningsAndAnnouncesNewOnes() throws {
        screenReader = true
        let controller = try makeController(live: false)
        controller.directions(to: cafe(controller))
        controller.startNav()
        controller.setPlaying(false)
        XCTAssertEqual(controller.state.phase.navigation?.warnings, RouteWarnings())

        // The outage data goes stale while the trip is open: the screen's periodic refresh shows it.
        session.staleOverlay = true
        XCTAssertEqual(controller.state.phase.navigation?.warnings.staleOverlay, false)
        controller.refreshRouteWarnings()
        XCTAssertEqual(controller.state.phase.navigation?.warnings.staleOverlay, true)
        XCTAssertEqual(announced, [Str.routeStaleOverlay.get(.en)])

        // A route update that cannot confirm widths says so at once.
        session.widthUnverified = true
        controller.confirmFloor("level-1f")
        XCTAssertEqual(controller.state.phase.navigation?.warnings, RouteWarnings(staleOverlay: true, widthUnverified: true))
        XCTAssertEqual(announced, [Str.routeStaleOverlay.get(.en), Str.routeWidthUnverified.get(.en)])

        // Fresh data clears the badge; nothing new is announced.
        session.staleOverlay = false
        controller.refreshRouteWarnings()
        XCTAssertEqual(controller.state.phase.navigation?.warnings, RouteWarnings(widthUnverified: true))
        XCTAssertEqual(announced.count, 2)
    }
}
