import Observation
import XCTest
@testable import StaNavi

final class StationControllerTests: XCTestCase {
    private var session: FakeSession!
    private var map: FakeMap!
    private var clock: Int64 = 1_000
    /// The map host: counts the frames the controller asks for.
    private var renders = 0
    /// How many session and map calls had been made at each frame asked for.
    private var renderedAt: [(session: Int, map: Int)] = []
    private var controller: StationController!
    private var defaultsSuiteName: String!
    private var defaults: UserDefaults!

    override func setUpWithError() throws {
        try super.setUpWithError()
        session = FakeSession()
        map = FakeMap()
        clock = 1_000
        renders = 0
        renderedAt = []
        defaultsSuiteName = "StationControllerTests.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: defaultsSuiteName))
        controller = StationController(
            session: session,
            requestRender: { [unowned self] in
                self.renders += 1
                self.renderedAt.append((session: self.session.calls.count, map: self.map.calls.count))
            },
            now: { [unowned self] in self.clock },
            defaults: defaults
        )
        controller.map = map
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .ja
        )
    }

    override func tearDownWithError() throws {
        controller = nil
        if let suiteName = defaultsSuiteName {
            defaults?.removePersistentDomain(forName: suiteName)
        }
        defaults = nil
        defaultsSuiteName = nil
        try super.tearDownWithError()
    }

    private var cafe: Poi { controller.state.pois.first { $0.poiId == "poi-cafe" }! }
    private var exitPoi: Poi { controller.state.pois.first { $0.poiId == "poi-exit" }! }
    private var navigation: Navigation? { controller.state.phase.navigation }
    private var preview: RoutePreview? { controller.state.phase.preview }

    func testLoadingPinsTheTravellerAtAnExitAndHidesHiddenPois() {
        let s = controller.state
        XCTAssertEqual(s.homePoiId, "poi-exit")
        XCTAssertEqual(s.pois.map(\.poiId), ["poi-cafe", "poi-exit"])
        XCTAssertEqual(session.count("position.pin"), 1)
        XCTAssertEqual(session.last("position.pin")?.object("at")?.string("poi_id"), "poi-exit")
        XCTAssertNotNil(s.here)
    }

    func testDirectionsPreviewAllProfilesThenDrawTheChosenOne() throws {
        controller.directions(to: cafe)
        let plans = session.calls.filter { $0.method == "route.plan" }.compactMap { $0.payload }
        // All profiles without guidance, then the chosen profile as the active route.
        XCTAssertEqual(plans.compactMap { $0.bool("guidance") }, [false, false, false, true])
        XCTAssertEqual(plans.last?.string("profile"), "fastest")
        XCTAssertEqual(plans.last?.bool("prefer_indoor"), false)
        // From where the traveller stands, not from a POI.
        XCTAssertEqual(plans.last?.object("from")?.string("level_id"), "level-1f")
        let phase = try XCTUnwrap(preview)
        XCTAssertEqual(phase.selected?.isRoute, true)
        XCTAssertNotNil(phase.selected?.guidance)
        XCTAssertEqual(Set(phase.options.keys), [.fastest, .shortest, .stepFree])
        XCTAssertEqual(map.count("map.frame_route"), 1)
    }

    func testARefusedStepFreeRouteIsShownAsRefusedAndCannotBeStarted() throws {
        session.stepFreeRefused = true
        controller.directions(to: cafe)
        let framedBefore = map.count("map.frame_route")
        controller.setProfile(.stepFree)
        let phase = try XCTUnwrap(preview)
        XCTAssertEqual(phase.selected?.outcome, "step_free_blocked_by_outage")
        XCTAssertEqual(map.count("map.frame_route"), framedBefore, "no stepped route is framed in its place")
        controller.startNav()
        XCTAssertNotNil(preview, "a refused route cannot be started")
    }

    func testNavigationWalksFollowsHeadingUpAndEndsCleanly() throws {
        controller.directions(to: cafe)
        controller.startNav()
        let started = try XCTUnwrap(navigation)
        XCTAssertTrue(started.walk.playing, "auto-walk is on by default")
        XCTAssertEqual(started.walk.totalM, 70, accuracy: 1e-9)
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "oblique_3d")
        // Heading north at the start: north is up.
        XCTAssertEqual(try XCTUnwrap(map.last("map.fly_to")?.double("azimuth_rad")), 0, accuracy: 1e-9)

        for _ in 0..<200 { controller.tick(0.2) } // 40 s at 1.3 m/s: round the corner, heading east
        let walking = try XCTUnwrap(navigation)
        XCTAssertGreaterThan(walking.walk.progressM, 30)
        XCTAssertEqual(try XCTUnwrap(map.last("map.fly_to")?.double("azimuth_rad")), -Double.pi / 2, accuracy: 1e-6)
        XCTAssertEqual(try XCTUnwrap(walking.progress).progressM, walking.walk.progressM, accuracy: 1e-9)

        controller.onUserGesture()
        XCTAssertEqual(navigation?.following, false)
        let flights = map.count("map.fly_to")
        controller.tick(0.2)
        XCTAssertEqual(map.count("map.fly_to"), flights, "no camera moves while the user holds the map")

        for _ in 0..<100 { controller.tick(0.25) }
        XCTAssertEqual(navigation?.arrived, true)

        let beforeEnd = map.calls.count
        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertEqual(session.count("route.clear"), 1)
        // Arrival exit preserves view mode and heading instead of forcing a 2D north-up whole-station snap:
        // clears selection, ensures destination storey, and smoothly eases over 800 ms to browse span.
        let endCalls = Array(map.calls.dropFirst(beforeEnd))
        XCTAssertEqual(
            endCalls.map { $0.method },
            ["map.clear_selection", "map.set_floor", "map.fly_to"]
        )
        XCTAssertFalse(endCalls.contains { $0.method == "map.set_mode" })
        XCTAssertFalse(endCalls.contains { $0.method == "map.frame_station" })
        let exitFly = try XCTUnwrap(map.last("map.fly_to"))
        XCTAssertEqual(try XCTUnwrap(exitFly.double("span_m")), StationController.arrivalExitSpanM, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(exitFly.double("duration_ms")), StationController.arrivalExitDurationMs, accuracy: 1e-9)
        XCTAssertNil(exitFly.double("azimuth_rad"))
        XCTAssertNil(exitFly.double("tilt_rad"))
        // The traveller stays where the walk ended.
        XCTAssertEqual(try XCTUnwrap(controller.state.here?.xyz.first), 40, accuracy: 1e-9)
    }

    func testOverviewFramesTheRouteAndHeadingUpResumesFollowing() {
        controller.directions(to: cafe)
        controller.startNav()
        controller.setFollowing(false)
        XCTAssertEqual(map.count("map.frame_route"), 2, "once for the preview, once for the overview")
        controller.setFollowing(true)
        XCTAssertEqual(navigation?.following, true)
        XCTAssertEqual(map.last("map.set_floor")?.string("level_id"), "level-1f")
    }

    func testPauseResumeAndReplay() throws {
        controller.directions(to: cafe)
        controller.startNav()
        controller.setPlaying(false)
        let paused = try XCTUnwrap(navigation).walk
        controller.tick(0.2)
        XCTAssertEqual(navigation?.walk, paused, "a paused walk does not move")
        controller.setPlaying(true)
        controller.tick(0.2)
        XCTAssertGreaterThan(try XCTUnwrap(navigation).walk.progressM, paused.progressM)

        for _ in 0..<400 { controller.tick(0.25) }
        XCTAssertEqual(navigation?.arrived, true)
        XCTAssertEqual(navigation?.walk.playing, false)
        // Playing after arrival walks the route again from the start, following the traveller.
        controller.onUserGesture()
        controller.setPlaying(true)
        let replay = try XCTUnwrap(navigation)
        XCTAssertEqual(replay.walk.progressM, 0)
        XCTAssertTrue(replay.walk.playing)
        XCTAssertTrue(replay.following)
        XCTAssertEqual(try XCTUnwrap(session.last("position.scrub")?.double("progress_m")), 0)
    }

    func testReplayingAfterArrivalFollowsTheTravellerAgainEvenIfTheMapWasLeftOnAnotherStorey() throws {
        controller.directions(to: cafe)
        controller.startNav()
        controller.setPlaying(true)
        for _ in 0..<10_000 where navigation?.arrived == false { controller.tick(1.0) }
        XCTAssertEqual(navigation?.arrived, true)
        let before = map.calls.count
        controller.setPlaying(true)
        XCTAssertTrue(map.calls.dropFirst(before).contains { $0.method == "map.set_floor" })
    }

    func testATripThatChangesStoreyEndsOnTheTravellersStoreyEvenWhenTheMapStoppedFollowing() throws {
        session.turnToB1f = true
        controller.directions(to: cafe)
        controller.startNav()
        // The whole route for the rest of the trip: nothing follows the traveller down to B1F.
        controller.setFollowing(false)
        for _ in 0..<400 { controller.tick(0.25) }
        XCTAssertEqual(navigation?.arrived, true)
        XCTAssertEqual(map.last("map.set_floor")?.string("level_id"), "level-1f")

        let beforeEnd = map.calls.count
        controller.endNav()
        let here = try XCTUnwrap(controller.state.here)
        XCTAssertEqual(here.floorShortName, "B1F")
        // The map lands on the destination storey before easing out to browse, without forcing whole-station overview.
        let ending = Array(map.calls.dropFirst(beforeEnd))
        XCTAssertEqual(ending.last { $0.method == "map.set_floor" }?.payload?.string("level_id"), here.levelId)
        let floorAt = try XCTUnwrap(ending.firstIndex { $0.method == "map.set_floor" })
        let flyAt = try XCTUnwrap(ending.firstIndex { $0.method == "map.fly_to" })
        XCTAssertLessThan(floorAt, flyAt)
        XCTAssertFalse(ending.contains { $0.method == "map.frame_station" })
        XCTAssertFalse(ending.contains { $0.method == "map.set_mode" })
    }

    func testBackingOutOfAPreviewPutsTheMapBackInPlanBeforeFocusingTheDestination() {
        controller.directions(to: cafe)
        let before = map.calls.count
        controller.back()
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        XCTAssertEqual(
            map.calls.dropFirst(before).map { $0.method },
            ["map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station", "map.focus_poi"]
        )
        XCTAssertEqual(map.last("map.focus_poi")?.bool("select"), true, "the place is picked out again")
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "plan_2d")
    }

    func testAViewportChangeDuringAPreviewFramesTheRouteAgain() {
        // Outside a preview a new size leaves the view alone.
        let idle = map.calls.count
        controller.onViewportChanged()
        XCTAssertEqual(map.calls.count, idle)
        controller.directions(to: cafe)
        let before = map.calls.count
        controller.onViewportChanged()
        XCTAssertEqual(map.calls.dropFirst(before).map { $0.method }, ["map.frame_route"])
    }

    func testAPreviewTheUserMovedIsNotFramedAgainUntilTheRouteChanges() {
        controller.directions(to: cafe)
        controller.onUserGesture()
        let moved = map.calls.count
        controller.onViewportChanged()
        XCTAssertEqual(map.calls.count, moved, "the sheet settling leaves the user's view alone")
        // A new route is framed, and from then on follows the room again.
        controller.setProfile(.stepFree)
        // Framed, then asked for the new route's floors.
        XCTAssertEqual(map.calls.suffix(2).map { $0.method }, ["map.frame_route", "map.route_floors"])
        let reframed = map.calls.count
        controller.onViewportChanged()
        XCTAssertEqual(map.calls.dropFirst(reframed).map { $0.method }, ["map.frame_route"])
        // So does a new preview after leaving this one.
        controller.onUserGesture()
        controller.back()
        controller.directions(to: cafe)
        let again = map.calls.count
        controller.onViewportChanged()
        XCTAssertEqual(map.calls.dropFirst(again).map { $0.method }, ["map.frame_route"])
    }

    func testClosingAPlaceClearsItsSelection() {
        controller.selectPoi("poi-cafe")
        XCTAssertEqual(map.last("map.focus_poi")?.bool("select"), true)
        let before = map.calls.count
        controller.back()
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertEqual(map.calls.dropFirst(before).map { $0.method }, ["map.clear_selection"])
        // Leaving it for search clears it too; a search cancelled from the station view changes nothing.
        controller.selectPoi("poi-cafe")
        controller.openSearch()
        XCTAssertEqual(map.calls.last?.method, "map.clear_selection")
        let searching = map.calls.count
        controller.back()
        XCTAssertEqual(map.calls.count, searching)
    }

    func testEndingATripLeavesNothingSelected() {
        // The destination was picked out from its place sheet, through the preview and the trip.
        controller.selectPoi("poi-cafe")
        controller.directions(to: cafe)
        controller.startNav()
        let lastSelect = map.calls.lastIndex { $0.method == "map.focus_poi" } ?? -1
        controller.endNav()
        let clearedAt = map.calls.lastIndex { $0.method == "map.clear_selection" } ?? -1
        XCTAssertGreaterThan(clearedAt, lastSelect, "the destination stays highlighted")
        XCTAssertFalse(map.calls.dropFirst(clearedAt + 1).contains { $0.method == "map.focus_poi" || $0.method == "map.pick" })
        // Back in Navigating never ends the trip; only explicit End clears selection and exits.
        controller.selectPoi("poi-cafe")
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertFalse(controller.back())
        XCTAssertNotNil(controller.state.phase.navigation)
        let before = map.calls.count
        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertEqual(map.calls.dropFirst(before).first?.method, "map.clear_selection")
    }

    func testBackingOutOfAPreviewClearsTheRouteAndReturnsToThePlace() {
        controller.directions(to: cafe)
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        XCTAssertEqual(session.count("route.clear"), 1)
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertFalse(controller.back())
    }

    func testStartHereOnAPlaceMakesItTheRouteOriginWithoutMovingTheTraveller() throws {
        let pins = session.count("position.pin")
        let here = controller.state.here
        controller.selectPoi(cafe.poiId)
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        controller.startFromHere(cafe)
        guard case .search(_, _, .pickEndpoint(let slot, let returnTo)) = controller.state.phase else {
            return XCTFail("expected to pick a destination, got \(controller.state.phase)")
        }
        XCTAssertEqual(slot, .destination)
        XCTAssertEqual(returnTo.origin, .place(cafe))
        XCTAssertEqual(returnTo.destination, .currentLocation)
        XCTAssertEqual(session.count("position.pin"), pins, "no teleport")
        XCTAssertEqual(controller.state.here, here)
        XCTAssertNil(controller.state.toast)
    }

    func testATapSelectsAPoiOrMovesTheTravellerWhenArmed() throws {
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[40.0,30.0,0.0]}}"#
        controller.onMapTap(x: 100, y: 200)
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        XCTAssertEqual(map.last("map.pick")?.bool("select"), true)

        controller.back()
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"#
        controller.armTeleport()
        let pins = session.count("position.pin")
        controller.onMapTap(x: 10, y: 20)
        XCTAssertEqual(map.last("map.pick")?.bool("select"), false)
        XCTAssertEqual(session.count("position.pin"), pins + 1)
        XCTAssertEqual(try XCTUnwrap(session.last("position.pin")?.object("at")?.double("x")), 12, accuracy: 1e-9)
        XCTAssertFalse(controller.state.teleportArmed)
        XCTAssertNotNil(controller.state.toast)
        XCTAssertEqual(controller.state.phase, .browse)
    }

    func testTapsAreIgnoredWhilePreviewingOrNavigating() {
        controller.directions(to: cafe)
        let picks = map.count("map.pick")
        controller.onMapTap(x: 1, y: 1)
        controller.startNav()
        controller.onMapTap(x: 1, y: 1)
        XCTAssertEqual(map.count("map.pick"), picks)
    }

    func testPositioningTimestampsNeverGoBackwards() {
        clock = 500 // the wall clock stepped back
        controller.resetHome()
        controller.resetHome()
        let stamps = session.calls.filter { $0.method == "position.pin" }.compactMap { $0.payload?.double("timestamp_ms") }
        XCTAssertEqual(stamps.count, 3)
        XCTAssertEqual(stamps, Array(Set(stamps)).sorted())
    }

    func testEveryLanguageReachesTheCoreAsItsBCP47Tag() {
        controller.openSearch()
        for lang in Lang.allCases {
            controller.setLang(lang)
            controller.setQuery("caf\(lang.bcp47)")
            XCTAssertEqual(session.last("search.query")?.string("lang"), lang.bcp47)
        }
    }

    func testSearchQueriesTheCoreInTheReadingLanguage() {
        controller.setLang(.en)
        controller.openSearch()
        controller.setQuery("caf")
        XCTAssertEqual(session.last("search.query")?.string("lang"), "en")
        guard case .search(_, let results, _) = controller.state.phase else { return XCTFail("not searching") }
        XCTAssertEqual(results.map(\.poiId), ["poi-cafe"])
        let queries = session.count("search.query")
        controller.setQuery("")
        XCTAssertEqual(session.count("search.query"), queries, "an empty query lists every place without asking the core")
        guard case .search(_, let all, _) = controller.state.phase else { return XCTFail("not searching") }
        XCTAssertEqual(all.map(\.poiId), ["poi-cafe", "poi-exit"])
    }

    /// Asserts that `action` asked the host for at least one frame after its map or mirrored session calls.
    private func assertRedraws(_ what: String, _ action: () -> Void, file: StaticString = #filePath, line: UInt = #line) {
        renders = 0
        let before = map.calls.count + session.calls.count
        action()
        XCTAssertGreaterThan(map.calls.count + session.calls.count, before, "\(what) made calls", file: file, line: line)
        XCTAssertGreaterThan(renders, 0, "\(what) requests a frame", file: file, line: line)
    }

    func testEveryMapChangeWakesTheRenderLoop() {
        assertRedraws("a floor change") { controller.setFloor(0) }
        assertRedraws("2D/3D") { controller.setMapMode(threeD: true) }
        assertRedraws("selecting a place") { controller.selectPoi("poi-cafe") }
        assertRedraws("directions") { controller.directions(to: cafe) }
        assertRedraws("a profile switch") { controller.setProfile(.stepFree) }
        assertRedraws("starting navigation") { controller.startNav() }
        assertRedraws("a walk step") { controller.tick(0.2) }
        assertRedraws("the overview") { controller.setFollowing(false) }
        assertRedraws("ending navigation") { controller.endNav() }
        assertRedraws("moving the start point") { controller.resetHome() }
        // A search touches neither the route nor the map: nothing to redraw.
        renders = 0
        controller.openSearch()
        controller.setQuery("caf")
        XCTAssertEqual(renders, 0)
    }

    func testARouteChangeInTheSessionAloneStillRedraws() throws {
        controller.directions(to: cafe)
        // route.clear goes to the session, which the map mirrors: a frame is asked for before any map call.
        let mapCalls = map.calls.count
        renderedAt = []
        controller.openSearch()
        let cleared = try XCTUnwrap(session.calls.lastIndex { $0.method == "route.clear" }) + 1
        XCTAssertTrue(renderedAt.contains { $0.session == cleared && $0.map == mapCalls })
    }

    func testOpeningSearchFromAPreviewPutsTheMapBackInPlan() throws {
        controller.directions(to: cafe)
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "oblique_3d")
        let beforeSearch = map.calls.count
        controller.openSearch()
        // The same plain station view a trip ends on: nothing selected, the traveller's storey, flat, north up, framed whole.
        XCTAssertEqual(
            map.calls.dropFirst(beforeSearch).map { $0.method },
            ["map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station"]
        )
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "plan_2d")
        XCTAssertEqual(try XCTUnwrap(map.last("map.fly_to")?.double("tilt_rad")), 0, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(map.last("map.fly_to")?.double("azimuth_rad")), 0, accuracy: 1e-9)
        // Cancelling the search changes the view no further.
        let afterSearch = map.calls.count
        controller.back()
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertEqual(map.calls.count, afterSearch)
    }

    func testOpeningSearchOutsideAPreviewLeavesTheMapAlone() {
        // A 3D view the user chose in the station view survives a search.
        let before = map.calls.count
        controller.openSearch()
        XCTAssertEqual(map.calls.count, before)
    }

    func testOpeningSearchFromAPreviewDropsThePreviewedRoute() {
        controller.directions(to: cafe)
        controller.openSearch()
        XCTAssertEqual(session.count("route.clear"), 1)
        guard case .search = controller.state.phase else { return XCTFail("not searching") }
        controller.back()
        XCTAssertEqual(controller.state.phase, .browse)
        // Search from anywhere else has no route to drop.
        controller.openSearch()
        XCTAssertEqual(session.count("route.clear"), 1)
    }

    func testAZeroLengthRouteArrivesAtOnce() throws {
        let exit = try XCTUnwrap(controller.state.pois.first { $0.poiId == "poi-exit" })
        controller.directions(to: exit)
        controller.startNav()
        let started = try XCTUnwrap(navigation)
        XCTAssertEqual(started.walk.totalM, 0)
        XCTAssertTrue(started.arrived)
        // The walk clock stops instead of ticking forever on a trip that never moves.
        controller.tick(0.2)
        XCTAssertEqual(navigation?.walk.playing, false)
        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)
    }

    func testSpeedIsClampedAndCarriedIntoTheWalk() {
        controller.setSpeed(100)
        XCTAssertEqual(controller.state.walkSpeed, DemoWalk.maxSpeed)
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertEqual(navigation?.walk.speed, DemoWalk.maxSpeed)
        controller.setSpeed(0)
        XCTAssertEqual(navigation?.walk.speed, DemoWalk.minSpeed)
    }

    func testSwapEndpointsReversesCurrentLocationAndPoiAsWellAsPoiToPoi() throws {
        controller.directions(to: cafe)
        controller.swapEndpoints()
        let swapped = try XCTUnwrap(preview)
        XCTAssertEqual(swapped.origin, .place(cafe))
        XCTAssertEqual(swapped.destination, .currentLocation)
        let lastPlan = try XCTUnwrap(session.last("route.plan"))
        XCTAssertEqual(lastPlan.object("from")?.string("poi_id"), "poi-cafe")
        XCTAssertEqual(lastPlan.object("to")?.string("level_id"), "level-1f")

        // Backing out when destination is currentLocation returns cleanly to browse.
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .browse)

        // POI ↔ POI swap.
        controller.directions(to: cafe)
        controller.editEndpoint(.origin)
        controller.selectPoi("poi-exit")
        let poiToPoi = try XCTUnwrap(preview)
        XCTAssertEqual(poiToPoi.origin, .place(exitPoi))
        XCTAssertEqual(poiToPoi.destination, .place(cafe))

        controller.swapEndpoints()
        let reversed = try XCTUnwrap(preview)
        XCTAssertEqual(reversed.origin, .place(cafe))
        XCTAssertEqual(reversed.destination, .place(exitPoi))
        let reversedPlan = try XCTUnwrap(session.last("route.plan"))
        XCTAssertEqual(reversedPlan.object("from")?.string("poi_id"), "poi-cafe")
        XCTAssertEqual(reversedPlan.object("to")?.string("poi_id"), "poi-exit")
    }

    func testEditingFromAndToViaSearchAndCancellingPreservesPreview() throws {
        controller.directions(to: cafe)
        let initial = try XCTUnwrap(preview)

        let clearsBefore = session.count("route.clear")
        controller.editEndpoint(.origin)
        guard case .search(_, _, .pickEndpoint(let slot, _)) = controller.state.phase else {
            return XCTFail("expected endpoint search")
        }
        XCTAssertEqual(slot, .origin)
        controller.setQuery("caf")
        guard case .search(_, _, .pickEndpoint) = controller.state.phase else {
            return XCTFail("setQuery must preserve endpoint search purpose")
        }
        // Stray map taps during endpoint search are ignored and do not drop out of endpoint picking.
        let picksBeforeTap = map.count("map.pick")
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[40.0,30.0,0.0]}}"#
        controller.onMapTap(x: 100, y: 200)
        XCTAssertEqual(map.count("map.pick"), picksBeforeTap)
        guard case .search(_, _, .pickEndpoint) = controller.state.phase else {
            return XCTFail("map tap must be ignored during endpoint search")
        }
        XCTAssertTrue(controller.back())
        XCTAssertEqual(preview, initial)
        XCTAssertEqual(session.count("route.clear"), clearsBefore)

        // Pick From via search.
        controller.editEndpoint(.origin)
        controller.selectPoi("poi-exit")
        let afterFrom = try XCTUnwrap(preview)
        XCTAssertEqual(afterFrom.origin, .place(exitPoi))
        XCTAssertEqual(afterFrom.destination, .place(cafe))

        // Pick To via Current location shortcut (not on the other end).
        controller.editEndpoint(.destination)
        controller.selectCurrentLocationForEndpoint()
        let afterToCurrent = try XCTUnwrap(preview)
        XCTAssertEqual(afterToCurrent.origin, .place(exitPoi))
        XCTAssertEqual(afterToCurrent.destination, .currentLocation)

        // Selecting Current location when already on the other end swaps cleanly.
        controller.editEndpoint(.origin)
        controller.selectCurrentLocationForEndpoint()
        let swappedCurrent = try XCTUnwrap(preview)
        XCTAssertEqual(swappedCurrent.origin, .currentLocation)
        XCTAssertEqual(swappedCurrent.destination, .place(exitPoi))
    }

    func testPickOnMapSetsFromAndToAndOffMapShowsToastWithoutClosing() throws {
        controller.directions(to: cafe)
        let beforePick = try XCTUnwrap(preview)

        controller.editEndpoint(.origin)
        controller.beginMapPick()
        XCTAssertNotNil(controller.state.phase.mapPick)

        let picksBeforeTap = map.count("map.pick")
        controller.onMapTap(x: 50, y: 60)
        XCTAssertEqual(map.count("map.pick"), picksBeforeTap)

        map.pickJSON = #"{"hit":null}"#
        controller.confirmMapPick(x: 180, y: 300)
        XCTAssertNotNil(controller.state.phase.mapPick)
        XCTAssertNotNil(controller.state.toast)

        XCTAssertTrue(controller.back())
        XCTAssertEqual(preview, beforePick)

        // Confirming an on-map coordinate sets From and replans.
        controller.editEndpoint(.origin)
        controller.beginMapPick()
        map.pickJSON = #"{"hit":{"floor":0,"level_id":"level-b1f","unit_id":null,"poi_id":null,"enu":[14.5,8.25,-6.0]}}"#
        controller.confirmMapPick(x: 180, y: 300)
        let afterFrom = try XCTUnwrap(preview)
        XCTAssertEqual(afterFrom.origin, .picked(PickedPoint(x: 14.5, y: 8.25, levelId: "level-b1f", floorShortName: "B1F")))
        let fromObj = try XCTUnwrap(session.last("route.plan")?.object("from"))
        XCTAssertEqual(try XCTUnwrap(fromObj.double("x")), 14.5, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(fromObj.double("y")), 8.25, accuracy: 1e-9)
        XCTAssertEqual(fromObj.string("level_id"), "level-b1f")

        // Confirming a map pick for To with a POI hit resolves to that POI.
        controller.editEndpoint(.destination)
        controller.beginMapPick()
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-exit","enu":[0.0,0.0,0.0]}}"#
        controller.confirmMapPick(x: 180, y: 300)
        let afterTo = try XCTUnwrap(preview)
        XCTAssertEqual(afterTo.destination, .place(exitPoi))
    }

    func testSetQueryOutsideSearchDoesNotClobberPickOnMap() throws {
        controller.directions(to: cafe)
        let beforePick = try XCTUnwrap(preview)

        controller.editEndpoint(.origin)
        controller.beginMapPick()
        let pickPhase = controller.state.phase
        XCTAssertEqual(pickPhase, .pickOnMap(slot: .origin, returnTo: beforePick))

        let queriesBefore = session.count("search.query")
        controller.setQuery("")
        XCTAssertEqual(controller.state.phase, pickPhase, "late TextField flush must not overwrite PickOnMap")
        controller.setQuery("cafe")
        XCTAssertEqual(controller.state.phase, pickPhase, "late search query must not overwrite PickOnMap")
        XCTAssertEqual(session.count("search.query"), queriesBefore, "ignored setQuery must not query the core")
    }

    func testSameOriginAndDestinationShowsCalmEmptyStateWithoutRouting() throws {
        controller.directions(to: cafe)
        let plansBefore = session.count("route.plan")
        let clearsBefore = session.count("route.clear")

        controller.editEndpoint(.origin)
        controller.selectPoi("poi-cafe")
        let samePoi = try XCTUnwrap(preview)
        XCTAssertTrue(samePoi.sameEndpoints)
        XCTAssertNil(samePoi.selected)
        XCTAssertEqual(session.count("route.plan"), plansBefore)
        XCTAssertEqual(session.count("route.clear"), clearsBefore + 1)
        controller.startNav()
        XCTAssertNotNil(preview, "cannot start nav when origin equals destination")

        controller.swapEndpoints()
        XCTAssertEqual(session.count("route.plan"), plansBefore)
        XCTAssertEqual(preview?.sameEndpoints, true)

        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[10.0,20.0,0.0]}}"#
        controller.editEndpoint(.origin)
        controller.beginMapPick()
        controller.confirmMapPick(x: 100, y: 100)
        let plansAfterOne = session.count("route.plan")
        XCTAssertEqual(preview?.sameEndpoints, false)

        controller.editEndpoint(.destination)
        controller.beginMapPick()
        controller.confirmMapPick(x: 100, y: 100)
        XCTAssertEqual(preview?.sameEndpoints, true)
        XCTAssertEqual(session.count("route.plan"), plansAfterOne)
    }

    func testStepFreeRefusalSurvivesSwapAndPreferIndoorToggle() throws {
        session.stepFreeRefused = true
        controller.directions(to: cafe)
        controller.setProfile(.stepFree)
        let framedBefore = map.count("map.frame_route")
        XCTAssertEqual(preview?.selected?.outcome, "step_free_blocked_by_outage")

        controller.swapEndpoints()
        let afterSwap = try XCTUnwrap(preview)
        XCTAssertEqual(afterSwap.profile, .stepFree)
        XCTAssertEqual(afterSwap.selected?.outcome, "step_free_blocked_by_outage")
        XCTAssertEqual(map.count("map.frame_route"), framedBefore, "no stepped route framed after swap")
        controller.startNav()
        XCTAssertNotNil(preview)

        controller.setPreferIndoor(true)
        let afterIndoor = try XCTUnwrap(preview)
        XCTAssertEqual(afterIndoor.profile, .stepFree)
        XCTAssertTrue(afterIndoor.preferIndoor)
        XCTAssertEqual(afterIndoor.selected?.outcome, "step_free_blocked_by_outage")
        XCTAssertEqual(map.count("map.frame_route"), framedBefore, "no stepped route framed after preferIndoor toggle")
    }

    func testPreferIndoorToggleAndFastestProfileArePassedInRoutePlan() throws {
        controller.directions(to: cafe, profile: .shortest)
        XCTAssertEqual(session.last("route.plan")?.string("profile"), "shortest")
        XCTAssertEqual(session.last("route.plan")?.bool("prefer_indoor"), false)

        controller.setProfile(.fastest)
        XCTAssertEqual(session.last("route.plan")?.string("profile"), "fastest")

        controller.setPreferIndoor(true)
        XCTAssertEqual(preview?.preferIndoor, true)
        let latestPlans = session.calls.filter { $0.method == "route.plan" }.suffix(4).compactMap { $0.payload }
        XCTAssertEqual(latestPlans.count, 4)
        XCTAssertTrue(latestPlans.allSatisfy { $0.bool("prefer_indoor") == true })
        XCTAssertEqual(latestPlans.last?.string("profile"), "fastest")
    }

    func testFailedRoutePlanClearsStaleMapRouteAndExposesNoRouteState() throws {
        controller.directions(to: cafe)
        XCTAssertNotNil(preview?.selected?.guidance)
        let clearsBefore = session.count("route.clear")
        let framesBefore = map.count("map.frame_route")

        // Editing origin to a picked point where route.plan throws no_node_nearby clears the previous route ribbon.
        session.routePlanErrorCode = "no_node_nearby"
        controller.editEndpoint(.origin)
        controller.beginMapPick()
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[99.0,99.0,0.0]}}"#
        controller.confirmMapPick(x: 180, y: 300)

        let failed = try XCTUnwrap(preview)
        XCTAssertEqual(failed.origin, .picked(PickedPoint(x: 99.0, y: 99.0, levelId: "level-1f", floorShortName: "1F")))
        XCTAssertEqual(failed.destination, .place(cafe))
        XCTAssertFalse(failed.sameEndpoints)
        XCTAssertNil(failed.selected)
        XCTAssertTrue(failed.options.isEmpty)
        XCTAssertEqual(session.count("route.clear"), clearsBefore + 1, "stale route ribbon is cleared on failure")
        XCTAssertEqual(map.count("map.frame_route"), framesBefore, "no route is framed on failure")
        controller.startNav()
        XCTAssertNotNil(preview, "cannot start nav when no route was found")

        // Switching to a profile whose guided route.plan fails also clears stale cached option and map route.
        session.routePlanErrorCode = nil
        controller.directions(to: cafe)
        let clearsAfterValid = session.count("route.clear")
        session.routePlanErrorCode = "no_node_nearby"
        controller.setProfile(.shortest)
        let switchedFailed = try XCTUnwrap(preview)
        XCTAssertNil(switchedFailed.selected)
        XCTAssertEqual(session.count("route.clear"), clearsAfterValid + 1)
    }

    func testStartingNavigationFromNonCurrentPoiOriginWorksCleanly() throws {
        controller.directions(to: cafe)
        controller.editEndpoint(.origin)
        controller.selectPoi("poi-exit")

        let activePreview = try XCTUnwrap(preview)
        XCTAssertEqual(activePreview.origin, .place(exitPoi))
        XCTAssertEqual(activePreview.destination, .place(cafe))
        let planCall = try XCTUnwrap(session.last("route.plan"))
        XCTAssertEqual(planCall.object("from")?.string("poi_id"), "poi-exit")
        XCTAssertEqual(planCall.object("to")?.string("poi_id"), "poi-cafe")
        XCTAssertEqual(planCall.object("labels")?.object("origin")?.string("en"), "South Exit")
        XCTAssertEqual(planCall.object("labels")?.object("destination")?.string("en"), "Cafe")

        controller.startNav()
        let nav = try XCTUnwrap(navigation)
        XCTAssertEqual(nav.destination, .place(cafe))
        XCTAssertTrue(nav.plan.isRoute)
        XCTAssertEqual(nav.walk.totalM, 70, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(session.last("position.scrub")?.double("progress_m")), 0, accuracy: 1e-9)

        controller.tick(1.0)
        XCTAssertGreaterThan(try XCTUnwrap(navigation).walk.progressM, 0)
        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)
    }

    // MARK: Markers: the selected point and floor-by-floor route paging

    private let spotJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":"unit-concourse","poi_id":null,"enu":[12.5,8.0,0.0]}}"#
    private let spot = PickedPoint(x: 12.5, y: 8.0, levelId: "level-1f", floorShortName: "1F")

    private func sentMarkers() -> [[String: Any]] {
        (map.last("map.set_markers")?["markers"] as? [[String: Any]]) ?? []
    }

    func testATapOnAnEmptyStretchOfFloorDropsAPinAndOpensTheSelectedPoint() throws {
        map.pickJSON = spotJSON
        controller.onMapTap(x: 120, y: 300)
        XCTAssertEqual(controller.state.phase, .designated(spot))
        // The unit under the spot is not what was chosen.
        XCTAssertEqual(map.calls.last { $0.method != "map.set_markers" && $0.method != "map.fly_to" }?.method, "map.clear_selection")
        // The camera glides the pin clear of the taller sheet the selected point opens.
        let flown = try XCTUnwrap(map.last("map.fly_to"))
        XCTAssertEqual(try XCTUnwrap(flown.double("east")), 12.5, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(flown.double("north")), 8.0, accuracy: 1e-9)
        XCTAssertEqual(Set(flown.keys), ["east", "north"])
        let marker = try XCTUnwrap(sentMarkers().first)
        XCTAssertEqual(sentMarkers().count, 1)
        XCTAssertEqual(marker.string("class"), "designated_point")
        XCTAssertEqual((marker["id"] as? NSNumber)?.intValue, StationController.markerDesignated)
        XCTAssertEqual(marker.string("level_id"), "level-1f")
        XCTAssertEqual(try XCTUnwrap(marker.double("east_m")), 12.5, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(marker.double("north_m")), 8.0, accuracy: 1e-9)
        XCTAssertEqual(controller.state.markers.map(\.kind), [.designatedPoint])

        // Another spot moves the pin; a place opens the place and the pin goes.
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[3.0,4.0,0.0]}}"#
        controller.onMapTap(x: 10, y: 10)
        XCTAssertEqual(try XCTUnwrap(sentMarkers().first?.double("east_m")), 3.0, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(map.last("map.fly_to")?.double("north")), 4.0, accuracy: 1e-9)
        let flights = map.count("map.fly_to")
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[40.0,30.0,0.0]}}"#
        controller.onMapTap(x: 100, y: 200)
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        XCTAssertTrue(sentMarkers().isEmpty)
        XCTAssertEqual(map.count("map.fly_to"), flights, "only a bare spot moves the camera")
    }

    func testClosingTheSelectedPointClearsItsPinAndAMissSetsNothing() {
        // Off the station: nothing to pin, and no marker call for an empty set the map already has.
        controller.onMapTap(x: 1, y: 1)
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertEqual(map.count("map.set_markers"), 0)

        map.pickJSON = spotJSON
        controller.onMapTap(x: 120, y: 300)
        XCTAssertEqual(sentMarkers().count, 1)
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertTrue(sentMarkers().isEmpty)
        XCTAssertTrue(controller.state.markers.isEmpty)
        XCTAssertEqual(map.count("map.set_markers"), 2)
    }

    func testTheSelectedPointFeedsARouteEitherWay() throws {
        map.pickJSON = spotJSON
        controller.onMapTap(x: 120, y: 300)
        controller.directionsToPoint()
        let shown = try XCTUnwrap(preview)
        XCTAssertEqual(shown.destination, .picked(spot))
        XCTAssertEqual(shown.origin, .currentLocation)
        let to = try XCTUnwrap(session.last("route.plan")?.object("to"))
        XCTAssertEqual(try XCTUnwrap(to.double("x")), 12.5, accuracy: 1e-9)
        XCTAssertEqual(to.string("level_id"), "level-1f")
        XCTAssertTrue(sentMarkers().isEmpty, "the pin gives way to the route")

        controller.back()
        controller.onMapTap(x: 120, y: 300)
        controller.startFromPoint()
        guard case .search(_, _, .pickEndpoint(let slot, let returnTo)) = controller.state.phase else {
            return XCTFail("expected to pick a destination, got \(controller.state.phase)")
        }
        XCTAssertEqual(slot, .destination)
        XCTAssertEqual(returnTo.origin, .picked(spot))
        let from = try XCTUnwrap(session.last("route.plan")?.object("from"))
        XCTAssertEqual(try XCTUnwrap(from.double("y")), 8.0, accuracy: 1e-9)
    }

    func testARoutePreviewPagesItsPlanFloorByFloor() throws {
        map.responses["map.route_floors"] = routeFloorsJSON
        controller.directions(to: cafe)
        XCTAssertEqual(try XCTUnwrap(preview).floors.map(\.levelId), ["level-1f", "level-b1f"])
        XCTAssertNil(try XCTUnwrap(preview).leg, "the 3D overview shows the whole trip")
        XCTAssertEqual(map.count("map.set_markers"), 0)

        // To the plan: the first leg, with a bubble on to B1F at its landing.
        controller.setMapMode(threeD: false)
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "plan_2d")
        XCTAssertEqual((map.last("map.show_route_floor")?["leg_index"] as? NSNumber)?.intValue, 0)
        var bubble = try XCTUnwrap(sentMarkers().first)
        XCTAssertEqual(sentMarkers().count, 1)
        XCTAssertEqual(bubble.string("class"), "transition_next")
        XCTAssertEqual(try XCTUnwrap(bubble.double("east_m")), 40.0, accuracy: 1e-9)
        XCTAssertEqual(bubble.string("level_id"), "level-1f")
        XCTAssertEqual(controller.state.markers.map(\.floorName), ["B1F"])

        // Tapping it pages to B1F, where a bubble leads back up.
        controller.onMarkerTap(StationController.markerNext)
        XCTAssertEqual(try XCTUnwrap(preview).leg, 1)
        XCTAssertEqual((map.last("map.show_route_floor")?["leg_index"] as? NSNumber)?.intValue, 1)
        bubble = try XCTUnwrap(sentMarkers().first)
        XCTAssertEqual(bubble.string("class"), "transition_back")
        XCTAssertEqual(bubble.string("level_id"), "level-b1f")
        XCTAssertEqual(controller.state.markers.map(\.floorName), ["1F"])
        // A new viewport frames the leg in view again, not the whole trip.
        let framed = map.count("map.frame_route")
        controller.onViewportChanged()
        XCTAssertEqual(map.count("map.frame_route"), framed)
        XCTAssertEqual((map.last("map.show_route_floor")?["leg_index"] as? NSNumber)?.intValue, 1)

        // The floor rail pages too: 1F is the first leg.
        let paged = map.count("map.show_route_floor")
        controller.setFloor(1)
        XCTAssertEqual(map.count("map.show_route_floor"), paged + 1)
        XCTAssertEqual(try XCTUnwrap(preview).leg, 0)
        controller.onMarkerTap(StationController.markerBack) // no leg before the first: nothing
        XCTAssertEqual(try XCTUnwrap(preview).leg, 0)

        // Back to 3D from the lower storey: the cut goes above the route's top storey (1F) before the
        // whole trip is framed, or the legs above B1F would be sliced off.
        controller.onMarkerTap(StationController.markerNext)
        XCTAssertEqual(try XCTUnwrap(preview).leg, 1)
        controller.setMapMode(threeD: true)
        XCTAssertEqual((map.last("map.set_floor")?["floor"] as? NSNumber)?.intValue, 1)
        let framing = map.calls.map { $0.method }.filter { ["map.set_floor", "map.frame_route", "map.show_route_floor"].contains($0) }
        XCTAssertEqual(Array(framing.suffix(2)), ["map.set_floor", "map.frame_route"])
        XCTAssertNil(try XCTUnwrap(preview).leg)
        XCTAssertEqual(map.count("map.frame_route"), framed + 1)
        XCTAssertTrue(sentMarkers().isEmpty)

        // Leaving the preview leaves no bubble behind.
        controller.setMapMode(threeD: false)
        XCTAssertEqual(sentMarkers().count, 1)
        controller.back()
        XCTAssertTrue(sentMarkers().isEmpty)
    }

    // MARK: Categories, result pins, and one-level back stack

    private func sentResultSet() -> [String] {
        (map.last("map.set_result_set")?["poi_ids"] as? [String]) ?? []
    }

    func testLoadFiltersZeroCountCategoriesAndReportsZones() throws {
        XCTAssertEqual(controller.state.categories.map(\.id), ["cafe"])
        XCTAssertEqual(controller.state.allCategories.map(\.id), ["cafe", "exit"])
        XCTAssertFalse(controller.state.hasZones)

        session.categoriesJSON = #"{"has_zones":true,"chips":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":2,"is_quick":true}],"categories":[{"id":"restroom","label":{"ja":"トイレ","en":"Restrooms"},"icon_id":"poi_default_toilet","count":2,"is_quick":true}]}"#
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .ja
        )
        XCTAssertTrue(controller.state.hasZones)
        XCTAssertEqual(controller.state.categories.map(\.id), ["restroom"])
    }

    func testResultSetsRankByWalkingFromTheTravellerAndOfferRecovery() throws {
        session.searchHitsJSON = #"{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f","walk_s":95.0,"walk_m":118.0,"zone_relation":"same_zone"}]}"#
        controller.openCategory(try XCTUnwrap(controller.state.categories.first))
        let rank = try XCTUnwrap(session.last("search.query")?.object("rank_by_walking"))
        let from = try XCTUnwrap(rank.object("from"))
        XCTAssertTrue(from["level_id"] != nil || from["poi_id"] != nil, "walks start where the route preview starts")
        XCTAssertEqual(rank.string("profile"), "fastest")
        let hit = try XCTUnwrap(controller.state.phase.results?.results.first)
        XCTAssertEqual(controller.state.phase.results?.results.count, 1)
        XCTAssertEqual(hit.walkMinutes, 2)
        XCTAssertFalse(hit.isViaGate)

        session.searchHitsJSON = #"{"hits":[],"recovery":{"other_zone":{"paid":"free","count":4},"suggested_chips":[]}}"#
        controller.setResultFilter(ResultFilter(thisFloor: false, paid: .paid, accessibleOnly: false))
        XCTAssertEqual(controller.state.phase.results?.recovery?.otherZone, SearchRecovery.OtherZone(paid: "free", count: 4))
        session.searchHitsJSON = nil
    }

    func testAnOutOfServiceOrViaGateFirstHitNeverBecomesTheHero() throws {
        XCTAssertFalse(controller.state.hasZones)
        let lift = #"{"poi_id":"poi-lift","name":{"ja":"エレベーター","en":"Elevator"},"category":"elevator","level_id":"level-1f","walk_s":10.0,"zone_relation":"same_zone","out_of_service":true}"#
        let cafe = #"{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"room","level_id":"level-1f","walk_s":95.0,"zone_relation":"same_zone"}"#
        session.searchHitsJSON = #"{"hits":[\#(lift),\#(cafe)]}"#
        controller.openCategory(try XCTUnwrap(controller.state.categories.first))
        let results = try XCTUnwrap(controller.state.phase.results?.results)
        XCTAssertEqual(results.map(\.outOfService), [true, false])
        XCTAssertNil(Poi.hero(of: results), "an out-of-service lift is never the hero")
        XCTAssertEqual(Poi.hero(of: Array(results.dropFirst()))?.poiId, "poi-cafe")

        var unranked = results[1]
        unranked.walkS = nil
        XCTAssertNil(Poi.hero(of: [unranked]))
        var viaGate = results[1]
        viaGate.zoneRelation = "via_gate"
        XCTAssertNil(Poi.hero(of: [viaGate]))
        XCTAssertNil(Poi.hero(of: []))
        session.searchHitsJSON = nil
    }

    func testOpeningCategoryPinsResultsAndSupportsOneLevelBackStack() throws {
        let chip = try XCTUnwrap(controller.state.categories.first)
        controller.openCategory(chip)

        let res = try XCTUnwrap(controller.state.phase.results)
        XCTAssertEqual(res.categoryId, "cafe")
        XCTAssertEqual(res.results.map(\.poiId), ["poi-cafe"])
        XCTAssertEqual(session.last("search.query")?.string("category"), "cafe")
        XCTAssertEqual(sentResultSet(), ["poi-cafe"])
        let resultSetCallsAfterOpen = map.count("map.set_result_set")

        // Tapping a result opens Place Detail while keeping result pins active.
        controller.selectPoi("poi-cafe")
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        XCTAssertEqual(map.count("map.set_result_set"), resultSetCallsAfterOpen, "pins stay active while inspecting a result")

        // Closing Detail returns to the result list, keeping result pins active.
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase.results?.categoryId, "cafe")
        XCTAssertEqual(map.calls.last?.method, "map.clear_selection")
        XCTAssertEqual(map.count("map.set_result_set"), resultSetCallsAfterOpen, "closing detail must not clear result pins")

        // Closing the result list clears map.set_result_set and returns to browse.
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertEqual(map.count("map.set_result_set"), resultSetCallsAfterOpen + 1)
        XCTAssertTrue(sentResultSet().isEmpty)
    }

    func testSubmittingSearchEntersResultSetAndPaidFilterHonorsHasZones() throws {
        controller.openSearch()
        controller.setQuery("cafe")
        controller.submitSearch()
        XCTAssertEqual(controller.state.phase.results?.query, "cafe")
        XCTAssertEqual(sentResultSet(), ["poi-cafe"])

        // When hasZones is false, paid filter is coerced back to .all and omitted from search.query.
        controller.setResultFilter(ResultFilter(thisFloor: true, paid: .paid, accessibleOnly: false), activeLevelId: "level-1f")
        XCTAssertEqual(controller.state.phase.results?.filter.paid, .all)
        XCTAssertEqual(session.last("search.query")?.string("level_id"), "level-1f")
        XCTAssertNil(session.last("search.query")?.string("paid"))

        // When hasZones is true, paid filter is forwarded to search.query.
        session.categoriesJSON = #"{"has_zones":true,"chips":[{"id":"cafe","label":{"ja":"カフェ","en":"Cafe"},"icon_id":"poi_default_shop","count":1,"is_quick":true}],"categories":[]}"#
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .ja
        )
        let chip = try XCTUnwrap(controller.state.categories.first)
        controller.openCategory(chip)
        controller.setResultFilter(ResultFilter(thisFloor: false, paid: .free, accessibleOnly: false))
        XCTAssertEqual(controller.state.phase.results?.filter.paid, .free)
        XCTAssertEqual(session.last("search.query")?.string("paid"), "free")
    }

    func testSwitchingFloorReQueriesResultsWhenThisFloorFilterIsActive() throws {
        let chip = try XCTUnwrap(controller.state.categories.first)
        controller.openCategory(chip)

        // Without thisFloor active, switching floors does not re-query search.query.
        let queriesBefore = session.count("search.query")
        controller.setFloor(0)
        XCTAssertEqual(session.count("search.query"), queriesBefore)

        // Enable thisFloor on 1F (floor index 1 -> level-1f).
        controller.setResultFilter(ResultFilter(thisFloor: true, paid: .all, accessibleOnly: false), activeLevelId: "level-1f")
        XCTAssertEqual(session.last("search.query")?.string("level_id"), "level-1f")
        XCTAssertEqual(sentResultSet(), ["poi-cafe"])

        // Switching to B1F (floor index 0 -> level-b1f) re-queries Results for B1F and refreshes result pins.
        session.searchHitsJSON = #"{"hits":[]}"#
        controller.setFloor(0)
        XCTAssertEqual(session.last("search.query")?.string("level_id"), "level-b1f")
        XCTAssertEqual(session.last("search.query")?.string("category"), "cafe")
        XCTAssertEqual(controller.state.phase.results?.results, [])
        XCTAssertTrue(sentResultSet().isEmpty)

        // Switching back to 1F restores the 1F results.
        session.searchHitsJSON = nil
        controller.setFloor(1)
        XCTAssertEqual(session.last("search.query")?.string("level_id"), "level-1f")
        XCTAssertEqual(controller.state.phase.results?.results.map(\.poiId), ["poi-cafe"])
        XCTAssertEqual(sentResultSet(), ["poi-cafe"])
    }

    // MARK: Active Nav HUD (`nav.*`) and 60 Hz Demo Walk Smoothness

    func testActiveNavLifecycleWiresRustNavMethodsAndPreservesStepFreeRefusal() throws {
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertEqual(session.count("nav.start"), 1)
        XCTAssertEqual(navigation?.nav?.phase.kind, "guiding")

        controller.navPause()
        XCTAssertEqual(session.count("nav.pause"), 1)
        XCTAssertEqual(navigation?.nav?.phase.kind, "paused")
        XCTAssertEqual(navigation?.walk.playing, false)

        controller.navResume()
        XCTAssertEqual(session.count("nav.resume"), 1)
        XCTAssertEqual(navigation?.nav?.phase.kind, "guiding")
        XCTAssertEqual(navigation?.walk.playing, true)

        controller.navStepNext()
        XCTAssertEqual(session.count("nav.step_through.next"), 1)
        XCTAssertEqual(navigation?.nav?.stepIndex, 2)

        controller.navStepPrev()
        XCTAssertEqual(session.count("nav.step_through.prev"), 1)
        XCTAssertEqual(navigation?.nav?.stepIndex, 1)

        controller.confirmFloor("level-b1f")
        XCTAssertEqual(session.last("nav.confirm_floor")?.string("level_id"), "level-b1f")
        XCTAssertEqual(map.last("map.set_floor")?.string("level_id"), "level-b1f")

        controller.acceptReroute()
        XCTAssertEqual(session.count("nav.reroute.accept"), 1)

        controller.dismissReroute()
        XCTAssertEqual(session.count("nav.reroute.decline"), 1)

        // ADR-05: refused step-free option switch mid-trip keeps active profile and shows toast.
        session.stepFreeRefused = true
        controller.setNavOptions(profile: .stepFree)
        XCTAssertEqual(navigation?.profile, .fastest)
        XCTAssertEqual(navigation?.nav?.prompt?.kind, "step_free_blocked")
        XCTAssertNotNil(controller.state.toast)

        // Valid option switch updates profile & preferIndoor.
        session.stepFreeRefused = false
        controller.setNavOptions(profile: .shortest, preferIndoor: true)
        XCTAssertEqual(navigation?.profile, .shortest)
        XCTAssertEqual(navigation?.preferIndoor, true)

        controller.peekRouteFloor(legIndex: 0, levelId: "level-1f")
        XCTAssertEqual(navigation?.following, false)
        XCTAssertEqual((map.last("map.show_route_floor")?["leg_index"] as? NSNumber)?.intValue, 0)

        controller.confirmArrival()
        XCTAssertEqual(session.count("nav.confirm_arrival"), 1)
        XCTAssertEqual(navigation?.arrived, true)

        controller.endNav()
        XCTAssertEqual(session.count("nav.end"), 1)
        XCTAssertEqual(controller.state.phase, .browse)
    }

    func testDemoWalkRunsAt60HzWithoutRedundantPerFrameStatePublishes() throws {
        controller.directions(to: cafe)
        controller.startNav()
        let scrubsBefore = session.count("position.scrub")
        let flightsBefore = map.count("map.fly_to")

        var statePublishes = 0
        for _ in 0..<60 {
            var mutated = false
            withObservationTracking {
                _ = controller.state
            } onChange: {
                mutated = true
            }
            controller.tick(1.0 / 60.0)
            if mutated { statePublishes += 1 }
        }

        // Smooth 60 Hz blue-dot scrub + camera follow lockstep.
        XCTAssertEqual(session.count("position.scrub") - scrubsBefore, 60)
        XCTAssertEqual(map.count("map.fly_to") - flightsBefore, 60)
        // Throttled ~5 Hz @Observable UI publishes (never 60 or 120 invalidations/sec).
        XCTAssertGreaterThanOrEqual(statePublishes, 4)
        XCTAssertLessThanOrEqual(statePublishes, 7)
        // Final scrub progress advanced by ~1.3 m over 1 second.
        let lastProgress = try XCTUnwrap(session.last("position.scrub")?.double("progress_m"))
        XCTAssertEqual(lastProgress, DemoWalk.walkMps, accuracy: 0.05)
    }

    func testBlockCurrentConnectorCallsRerouteAvoidingForDetourAndStepFreeRefusal() throws {
        session.guidanceOverrideJSON = """
        {"cumulative_m":[0.0,30.0,70.0],
         "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[0.0,30.0,0.0]},{"level":1,"xyz":[40.0,30.0,0.0]}],
         "steps":[
          {"instruction":{"ja":"出発","en":"Start"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
          {"instruction":{"ja":"エレベーターA","en":"Take Elevator A"},"maneuver":"take_elevator","distance_m":30.0,"cumulative_m":30.0,"level_id":"level-1f","asset_id":"elev-a"},
          {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":40.0,"cumulative_m":70.0,"level_id":"level-1f"}],
         "summary":{"distance_m":70.0,"duration_s":60.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":true}}
        """
        session.detourGuidanceJSON = """
        {"cumulative_m":[0.0,40.0,90.0],
         "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[0.0,40.0,0.0]},{"level":1,"xyz":[50.0,40.0,0.0]}],
         "steps":[
          {"instruction":{"ja":"出発","en":"Start"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
          {"instruction":{"ja":"エレベーターB","en":"Take Elevator B"},"maneuver":"take_elevator","distance_m":40.0,"cumulative_m":40.0,"level_id":"level-1f","asset_id":"elev-b"},
          {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":50.0,"cumulative_m":90.0,"level_id":"level-1f"}],
         "summary":{"distance_m":90.0,"duration_s":75.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":true}}
        """
        controller.directions(to: cafe)
        controller.setProfile(.stepFree)
        controller.startNav()

        let setOptionsBefore = session.count("nav.set_options")
        controller.blockCurrentConnector()

        XCTAssertEqual(session.count("route.reroute_avoiding"), 1)
        XCTAssertEqual(session.count("nav.set_options"), setOptionsBefore, "blockCurrentConnector must call route.reroute_avoiding, not nav.set_options")
        XCTAssertEqual(session.last("route.reroute_avoiding")?.string("asset_id"), "elev-a")
        XCTAssertGreaterThanOrEqual(session.count("nav.state"), 1)
        XCTAssertEqual(try XCTUnwrap(navigation?.plan.guidance?.totalM), 90.0, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(navigation?.walk.totalM), 90.0, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(navigation?.walk.progressM), 0.0, accuracy: 1e-9)

        // When no step-free detour remains, Rust finish() ends the active trip.
        // Controller must exit `.navigating` cleanly to `.preview` carrying the ADR-05 refusal (never dead `nav.*` state or silent stairs).
        let navCallsBeforeRefusal = session.calls.filter { $0.method.hasPrefix("nav.") }.count
        session.stepFreeRefused = true
        controller.blockCurrentConnector()

        XCTAssertEqual(session.count("route.reroute_avoiding"), 2)
        XCTAssertEqual(session.last("route.reroute_avoiding")?.string("asset_id"), "elev-b")
        XCTAssertEqual(session.count("nav.set_options"), setOptionsBefore)
        XCTAssertNil(navigation, "must exit .navigating when route.reroute_avoiding refuses and Rust ends the trip")
        let refusedPreview = try XCTUnwrap(preview)
        XCTAssertEqual(refusedPreview.destination, .place(cafe))
        XCTAssertEqual(refusedPreview.profile, .stepFree)
        XCTAssertEqual(refusedPreview.selected?.outcome, "step_free_blocked_by_outage")
        XCTAssertEqual(refusedPreview.selected?.isRoute, false)
        XCTAssertEqual(session.count("nav.end"), 0)
        XCTAssertNotNil(controller.state.toast)

        // Subsequent nav interactions must emit zero dead `nav.*` calls.
        controller.tick(0.5)
        controller.navPause()
        controller.navStepNext()
        XCTAssertEqual(session.calls.filter { $0.method.hasPrefix("nav.") }.count, navCallsBeforeRefusal)

        // Same clean exit to `.preview` when `route.reroute_avoiding` returns `no_route`.
        session.stepFreeRefused = false
        controller.directions(to: cafe)
        controller.startNav()
        let navCallsBeforeNoRoute = session.calls.filter { $0.method.hasPrefix("nav.") }.count
        session.noRouteRefused = true
        controller.blockCurrentConnector()

        XCTAssertNil(navigation)
        let noRoutePreview = try XCTUnwrap(preview)
        XCTAssertEqual(noRoutePreview.destination, .place(cafe))
        XCTAssertEqual(noRoutePreview.profile, .fastest)
        XCTAssertEqual(noRoutePreview.selected?.outcome, "no_route")
        XCTAssertEqual(noRoutePreview.selected?.isRoute, false)
        XCTAssertNotNil(controller.state.toast)
        controller.tick(0.5)
        controller.navPause()
        XCTAssertEqual(session.calls.filter { $0.method.hasPrefix("nav.") }.count, navCallsBeforeNoRoute)
    }

    func testSetNavOptionsNoRouteKeepsActiveProfileAndGuidanceIntact() throws {
        controller.directions(to: cafe)
        controller.startNav()
        let originalGuidance = try XCTUnwrap(navigation?.plan.guidance)

        session.noRouteRefused = true
        controller.setNavOptions(profile: .stepFree)

        let nav = try XCTUnwrap(navigation)
        XCTAssertEqual(nav.profile, .fastest, "ADR-05: no_route must leave active profile unchanged")
        XCTAssertEqual(nav.plan.guidance, originalGuidance)
        XCTAssertNotNil(controller.state.toast)
    }

    func testDemoWalkFollowPrefersRouteTangentOverEstimateHeading() throws {
        session.estimateHeadingDeg = 225.0
        controller.directions(to: cafe)
        controller.startNav()
        // Route begins heading due north (0 deg) -> camera azimuth must be 0, not -225 deg from estimate.heading_deg.
        XCTAssertEqual(try XCTUnwrap(map.last("map.fly_to")?.double("azimuth_rad")), 0.0, accuracy: 1e-9)
    }

    func testNavStartAndSetOptionsForwardFiveLanguageLocales() {
        controller.setLang(.zhHant)
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertEqual(session.last("nav.start")?.string("locale"), "zh-Hant")
        XCTAssertEqual(navigation?.nav?.locale, "zh-Hant")

        controller.setLang(.ko)
        XCTAssertEqual(session.last("nav.set_options")?.string("locale"), "ko")
        XCTAssertEqual(navigation?.nav?.locale, "ko")

        controller.setLang(.zhHans)
        XCTAssertEqual(session.last("nav.set_options")?.string("locale"), "zh-Hans")
        XCTAssertEqual(navigation?.nav?.locale, "zh-Hans")

        // Replaying after arrival also forwards the active 5-language locale in nav.start.
        for _ in 0..<400 { controller.tick(0.25) }
        XCTAssertEqual(navigation?.arrived, true)
        controller.setLang(.ko)
        controller.setPlaying(true)
        XCTAssertEqual(session.last("nav.start")?.string("locale"), "ko")
    }

    func testWiredCueDispatchPrepareVsRouteUpdatedCancelAndOutageHaptic() throws {
        let suiteName = "StationControllerTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let wiredSession = FakeSession()
        var spoken: [(String, String)] = []
        var haptics: [String] = []
        var cancels = 0

        let wired = StationController(
            session: wiredSession,
            requestRender: {},
            now: { [unowned self] in self.clock },
            defaults: defaults,
            onSpeak: { text, lang in spoken.append((text, lang)) },
            onCancelSpeech: { cancels += 1 },
            onHaptic: { kind in haptics.append(kind) },
            isHeadphonesConnected: { true }
        )
        wired.map = FakeMap()
        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        wired.load(info: info, pois: pois, lang: .en)
        XCTAssertEqual(cancels, 1, "load resets guidance and cancels speech")

        // Preferences persist to UserDefaults and reload cleanly.
        wired.setVoicePref(.full)
        wired.setPrepareHaptics(true)
        wired.setHapticsEnabled(true)
        XCTAssertEqual(defaults.string(forKey: "knz.voicePref"), "full")
        XCTAssertTrue(defaults.bool(forKey: "knz.prepareHaptics"))
        XCTAssertTrue(defaults.bool(forKey: "knz.hapticsEnabled"))

        let reloaded = StationController(session: FakeSession(), defaults: defaults)
        XCTAssertEqual(reloaded.state.voicePref, .full)
        XCTAssertTrue(reloaded.state.prepareHaptics)
        XCTAssertTrue(reloaded.state.hapticsEnabled)

        // Dispatch Prepare (haptic=nil in Rust -> tick when prepareHaptics=true) + RouteUpdated (always tick).
        wiredSession.navStateOverrideJSON = """
        {"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
         "phase":{"kind":"guiding","maneuver":1,"stage":"prepare"},"confidence":"high",
         "banner":{"glyph":"turn_right","countdown_m":20,"approximate":false,"primary":{"text":"Turn right","lang":"en"},"tone":"route","anchors":[]},
         "hud":{"remaining_m":50.0,"remaining_s":40.0,"progress":0.2,"floor_changes_left":0,"strip":[],"strip_at":0.2},
         "cues":[
           {"cue_seq":10,"kind":"prepare","spoken":{"text":"Prepare turn","lang":"en"},"voice_level":"full","timestamp_ms":1000},
           {"cue_seq":11,"kind":"route_updated","haptic":"tick","spoken":{"text":"Route updated","lang":"en"},"voice_level":"alerts","timestamp_ms":1001}
         ],
         "step_index":1,"step_count":4,"progress_m":10.0,"locale":"en","voice":"full"}
        """
        let wiredCafe = try XCTUnwrap(wired.state.pois.first { $0.poiId == "poi-cafe" })
        wired.directions(to: wiredCafe)
        wired.startNav()

        XCTAssertEqual(spoken.map(\.0), ["Prepare turn", "Route updated"])
        XCTAssertEqual(spoken.map(\.1), ["en", "en"])
        XCTAssertEqual(haptics, ["tick", "tick"])

        // Pause cancels speech.
        let cancelsBeforePause = cancels
        wired.setPlaying(false)
        XCTAssertGreaterThan(cancels, cancelsBeforePause)

        // Switching voicePref to .off cancels speech.
        let cancelsBeforeOff = cancels
        wired.setVoicePref(.off)
        XCTAssertGreaterThan(cancels, cancelsBeforeOff)

        // StepFree outage refusal fires distinct step_free_blocked haptic.
        wiredSession.stepFreeRefused = true
        haptics.removeAll()
        wired.setNavOptions(profile: .stepFree)
        XCTAssertTrue(haptics.contains("step_free_blocked"))

        // Settings "Feel turn patterns" preview fires directional haptics only while haptics are enabled.
        haptics.removeAll()
        wired.setHapticsEnabled(true)
        wired.previewHaptic("turn_left")
        wired.previewHaptic("turn_right")
        XCTAssertEqual(haptics, ["turn_left", "turn_right"])
        wired.setHapticsEnabled(false)
        wired.previewHaptic("turn_left")
        XCTAssertEqual(haptics, ["turn_left", "turn_right"])
        wired.setHapticsEnabled(true)

        // Ending navigation resets dispatcher and cancels speech.
        let cancelsBeforeEnd = cancels
        wired.endNav()
        XCTAssertGreaterThan(cancels, cancelsBeforeEnd)
    }

    func testApplyQuickPickAndMapTeleportPauseDemoWalkAndRebaseProgress() throws {
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertEqual(navigation?.walk.playing, true)

        controller.tick(1.0)
        XCTAssertGreaterThan(try XCTUnwrap(navigation?.walk.progressM), 0.0)

        let scrubsBeforeQuickPick = session.count("position.scrub")
        let pick = QuickPick(kind: "gate", nodeId: 10, levelId: "level-1f", poiId: "poi-cafe", labelJa: "カフェ", labelEn: "Cafe")
        controller.applyQuickPick(pick)

        let afterPick = try XCTUnwrap(navigation)
        XCTAssertFalse(afterPick.walk.playing, "applyQuickPick must pause Demo Walk so 60 Hz ticks do not overwrite the Tier 0 fix")
        XCTAssertEqual(afterPick.walk.progressM, session.quickPickProgressM, accuracy: 1e-9)

        // Subsequent 60 Hz ticks must not call position.scrub and clobber the manual fix.
        controller.tick(1.0 / 60.0)
        controller.tick(1.0 / 60.0)
        XCTAssertEqual(session.count("position.scrub"), scrubsBeforeQuickPick)
        XCTAssertEqual(try XCTUnwrap(navigation?.walk.progressM), session.quickPickProgressM, accuracy: 1e-9)

        // Resuming and launching map teleport from Fix Sheet must also pause Demo Walk immediately.
        controller.setPlaying(true)
        XCTAssertEqual(navigation?.walk.playing, true)
        controller.startMapTeleportFromFixSheet()
        XCTAssertEqual(navigation?.walk.playing, false)
        XCTAssertTrue(controller.state.teleportArmed)

        // Tapping the map while teleportArmed rebases progressM and keeps Demo Walk paused.
        let scrubsBeforePin = session.count("position.scrub")
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":"poi-cafe","enu":[12.0,30.0,0.0]}}"#
        controller.onMapTap(x: 100, y: 200)
        XCTAssertFalse(controller.state.teleportArmed)
        XCTAssertEqual(navigation?.walk.playing, false)
        XCTAssertEqual(try XCTUnwrap(navigation?.walk.progressM), session.pinProgressM, accuracy: 1e-9)
        controller.tick(1.0 / 60.0)
        XCTAssertEqual(session.count("position.scrub"), scrubsBeforePin)
    }

    func testFollowHeadingUsesLiveProgressNotFrozenWalkProgressM() throws {
        controller.directions(to: cafe)
        controller.startNav()
        controller.setPlaying(false)
        XCTAssertEqual(try XCTUnwrap(navigation?.walk.progressM), 0, accuracy: 1e-9)

        let liveHeading = 123.0
        session.estimateHeadingDeg = liveHeading
        controller.setLiveSensorsEnabled(true)
        let sensorPayload: [String: Any] = [
            "steps": [
                ["timestamp_ms": Int64(2000), "step_length_m": 0.7, "heading_deg": 90.0, "heading_accuracy_deg": 15.0, "heading_true": false, "pose_changed": false] as [String: Any],
            ],
        ]
        controller.onLiveSensorBatch(sensorPayload)
        controller.tick(0.016)

        let flyTo = map.last("map.fly_to")
        XCTAssertNotNil(flyTo)
        let azimuthRad = flyTo?.double("azimuth_rad")
        XCTAssertNotNil(azimuthRad, "follow must emit azimuth when live sensors provide heading")
        let resolvedHeadingDeg = -(azimuthRad ?? 0) * 180 / .pi
        XCTAssertEqual(resolvedHeadingDeg, liveHeading, accuracy: 0.5)
    }

    func testArrivalExitPreservesFloorModeAndHeadingWhileMidTripCancelResetsToPlan() throws {
        // 1. Mid-trip cancel (BEFORE arriving) still calls showStationPlan() (2D north-up overview).
        controller.directions(to: cafe)
        controller.startNav()
        controller.tick(0.2)
        XCTAssertEqual(navigation?.arrived, false)
        let beforeCancel = map.calls.count
        controller.endNav()
        let cancelCalls = Array(map.calls.dropFirst(beforeCancel))
        XCTAssertEqual(
            cancelCalls.map { $0.method },
            ["map.clear_selection", "map.set_floor", "map.set_mode", "map.fly_to", "map.frame_station"]
        )
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "plan_2d")

        // 2. Arrived exit preserves 3D mode, destination floor, and heading with 800 ms smooth ease.
        controller.directions(to: cafe)
        controller.startNav()
        controller.setMapMode(threeD: true)
        controller.confirmArrival()
        XCTAssertEqual(navigation?.arrived, true)
        let beforeDone = map.calls.count
        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)
        let doneCalls = Array(map.calls.dropFirst(beforeDone))
        XCTAssertEqual(doneCalls.map { $0.method }, ["map.clear_selection", "map.set_floor", "map.fly_to"])
        XCTAssertFalse(doneCalls.contains { $0.method == "map.set_mode" })
        XCTAssertFalse(doneCalls.contains { $0.method == "map.frame_station" })
        let exitFly = try XCTUnwrap(doneCalls.last { $0.method == "map.fly_to" }?.payload)
        XCTAssertEqual(try XCTUnwrap(exitFly.double("span_m")), StationController.arrivalExitSpanM, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(exitFly.double("duration_ms")), StationController.arrivalExitDurationMs, accuracy: 1e-9)
        XCTAssertNil(exitFly.double("azimuth_rad"))
        XCTAssertNil(exitFly.double("tilt_rad"))
        XCTAssertNil(exitFly["follow"])
    }

    func testArrivalOpenDetailsAndMySpotQuickSaveWorkOnArrivedDestination() throws {
        controller.directions(to: cafe)
        controller.startNav()
        controller.confirmArrival()
        XCTAssertEqual(navigation?.arrived, true)

        // Quick-save destination right on the arrival card.
        let saved = controller.toggleSavePoi(cafe)
        if case .saved = saved {
            // expected
        } else {
            XCTFail("expected .saved, got \(saved)")
        }
        XCTAssertTrue(controller.state.mySpots.contains { $0.poi?.poiId == cafe.poiId })

        // View details transitions directly to .detail(cafe) without resetting to whole-station 2D plan.
        let beforeDetails = map.calls.count
        controller.openArrivedDetails()
        XCTAssertEqual(controller.state.phase, .detail(cafe))
        let detailCalls = Array(map.calls.dropFirst(beforeDetails))
        XCTAssertFalse(detailCalls.contains { $0.method == "map.frame_station" })
        XCTAssertFalse(detailCalls.contains { $0.method == "map.set_mode" })
        XCTAssertEqual(detailCalls.last { $0.method == "map.focus_poi" }?.payload?.string("poi_id"), cafe.poiId)
    }

    func testScanAnchorAndHttpsDeepLinkUpdatePositionAndRouteToDestination() throws {
        session.scanAnchorJSON = """
        {
          "estimate": {"seq": 9, "xyz": [20.0, 5.0, 0.0], "level_id": "level-1f", "floor_short_name": "1F", "tier": "anchor", "accuracy_m": 1.0, "floor_locked": true},
          "anchor": {"anchor_id": "A3", "matched": "sign_code", "node_id": 1, "level_id": "level-1f", "to": "\(cafe.poiId)"},
          "to": "\(cafe.poiId)"
        }
        """
        let ok = controller.handleIncomingAnchorUrl("https://nav.example.invalid/anchor?code=A3&to=\(cafe.poiId)")
        XCTAssertTrue(ok)
        XCTAssertEqual(controller.state.here?.levelId, "level-1f")
        let preview = try XCTUnwrap(controller.state.phase.preview)
        XCTAssertEqual(preview.destination, .place(cafe))
    }

    func testTransitionBubblesRenderIn3DWhenInspectingARouteFloor() throws {
        map.responses["map.route_floors"] = routeFloorsJSON
        controller.directions(to: cafe)
        controller.setMapMode(threeD: true)
        XCTAssertNil(controller.state.phase.preview?.leg)
        // Picking a route storey on the floor rail in 3D pages to that leg and surfaces TransitionNext.
        controller.setFloor(1)
        let preview = try XCTUnwrap(controller.state.phase.preview)
        XCTAssertEqual(preview.leg, 0)
        let bubble = try XCTUnwrap(sentMarkers().first)
        XCTAssertEqual(sentMarkers().count, 1)
        XCTAssertEqual(bubble.string("class"), "transition_next")
        XCTAssertEqual(controller.state.markers.first?.floorName, "B1F")
    }

    func testManualPeekLocksViewedFloorDuringActiveNavUntilRecenter() throws {
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertEqual(navigation?.following, true)
        XCTAssertEqual(navigation?.manualPeek, false)

        // Tapping another floor enters ManualPeek and locks the floor against subsequent position updates.
        controller.setFloor(0)
        XCTAssertEqual(navigation?.following, false)
        XCTAssertEqual(navigation?.manualPeek, true)
        let setFloorsBeforeTick = map.count("map.set_floor")
        controller.tick(0.25)
        XCTAssertEqual(map.count("map.set_floor"), setFloorsBeforeTick)

        // Recenter / Locate releases ManualPeek and snaps back to the live floor.
        controller.locate()
        XCTAssertEqual(navigation?.following, true)
        XCTAssertEqual(navigation?.manualPeek, false)
    }

    func testShowDemoControlsDefaultsOffAndDemoWalkStillAdvances() throws {
        let suiteName = "test.ux1.demo.\(UUID().uuidString)"
        let defs = UserDefaults(suiteName: suiteName)!
        defer { defs.removePersistentDomain(forName: suiteName) }

        let demoController = StationController(session: session, defaults: defs)
        demoController.map = map
        demoController.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )

        XCTAssertFalse(demoController.state.showDemoControls, "showDemoControls defaults OFF for clean production-look Demo Walk")
        XCTAssertTrue(demoController.state.autoWalk)

        demoController.directions(to: cafe)
        demoController.startNav()
        for _ in 0..<8 {
            demoController.tick(0.25)
        }
        let moved = try XCTUnwrap(demoController.state.phase.navigation)
        XCTAssertGreaterThan(moved.walk.progressM, 1.0, "Demo Walk advances smoothly while scrubber is hidden")

        demoController.setShowDemoControls(true)
        XCTAssertTrue(demoController.state.showDemoControls)
        demoController.scrubDemoProgress(25.0)
        XCTAssertEqual(try XCTUnwrap(demoController.state.phase.navigation).walk.progressM, 25.0, accuracy: 0.01)
    }

    func testEndNavShows5sUndoToastAndUndoRestoresActiveNavigation() throws {
        controller.directions(to: cafe)
        controller.startNav()
        for _ in 0..<10 {
            controller.tick(0.25)
        }
        let progressBeforeEnd = try XCTUnwrap(navigation).walk.progressM
        XCTAssertGreaterThan(progressBeforeEnd, 2.0)

        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)
        let toast = try XCTUnwrap(controller.state.toast)
        XCTAssertEqual(toast.text, Str.routeEnded)
        XCTAssertEqual(toast.actionLabel, Str.undo)
        XCTAssertEqual(toast.action, .undoEndNav)
        XCTAssertEqual(toast.durationMs, StationController.undoToastDurationMs)

        controller.undoEndNav()
        let restored = try XCTUnwrap(navigation)
        XCTAssertEqual(restored.walk.progressM, progressBeforeEnd, accuracy: 0.01)
        XCTAssertEqual(restored.destination, .place(cafe))
        XCTAssertNil(controller.state.toast)

        // Expiring the Undo toast discards the snapshot.
        controller.endNav()
        let expiredToast = try XCTUnwrap(controller.state.toast)
        controller.consumeToast(expiredToast.id)
        controller.undoEndNav()
        XCTAssertEqual(controller.state.phase, .browse)
    }

    func testReducedAccuracyAndDeniedLocationSurfaceContextualFeedback() throws {
        let suiteName = "test.ux1.loc.\(UUID().uuidString)"
        let defs = UserDefaults(suiteName: suiteName)!
        defer { defs.removePersistentDomain(forName: suiteName) }

        let locController = StationController(session: session, defaults: defs)
        locController.map = map
        locController.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )

        locController.setLiveSensorsEnabled(true)
        locController.onLocationStatusChanged(.authorizedReducedAccuracy)
        XCTAssertTrue(locController.state.liveSensorsEnabled)
        let hintToast = try XCTUnwrap(locController.state.toast)
        XCTAssertEqual(hintToast.text, Str.reducedAccuracyHint)
        XCTAssertEqual(hintToast.actionLabel, Str.openSettings)
        XCTAssertEqual(hintToast.action, .openSettings)

        locController.consumeToast(hintToast.id)
        locController.onLocationStatusChanged(.denied)
        XCTAssertFalse(locController.state.liveSensorsEnabled, "denied permission reverts Live Sensors toggle OFF")
        let deniedToast = try XCTUnwrap(locController.state.toast)
        XCTAssertEqual(deniedToast.text, Str.sensorPermissionDenied)
        XCTAssertEqual(deniedToast.actionLabel, Str.openSettings)
        XCTAssertEqual(deniedToast.action, .openSettings)
    }

    func testScreenReaderActiveRoutesCuesToAnnouncementWithZeroTTS() throws {
        var spokenCount = 0
        var announcements: [(String, AnnouncePriority)] = []
        let suiteName = "test.ux1.sr.\(UUID().uuidString)"
        let defs = UserDefaults(suiteName: suiteName)!
        defer { defs.removePersistentDomain(forName: suiteName) }

        let srController = StationController(
            session: session,
            defaults: defs,
            onSpeak: { _, _ in spokenCount += 1 },
            isScreenReaderActive: { true },
            onAnnounce: { text, _, priority in announcements.append((text, priority)) }
        )
        srController.map = map
        srController.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )
        session.navStateOverrideJSON = """
        {"seq":1,"fence":{"package_generation":1,"overlay_revision":0},"mode":"live",
         "phase":{"kind":"guiding","maneuver":1,"stage":"prepare"},"confidence":"high",
         "banner":{"glyph":"turn_left","countdown_m":20,"approximate":false,"primary":{"text":"Turn left","lang":"en"},"tone":"route","anchors":[]},
         "hud":{"remaining_m":50.0,"remaining_s":40.0,"progress":0.2,"floor_changes_left":0,"strip":[],"strip_at":0.2},
         "cues":[
           {"cue_seq":1,"kind":"prepare","voice_level":"full","spoken":{"text":"In 20 meters turn left","lang":"en"},"timestamp_ms":1000},
           {"cue_seq":2,"kind":"act","haptic":"double","voice_level":"alerts","spoken":{"text":"Turn left now","lang":"en"},"timestamp_ms":1001}
         ],
         "step_index":1,"step_count":4,"progress_m":10.0,"locale":"en","voice":"full"}
        """
        srController.directions(to: cafe)
        srController.startNav()

        XCTAssertEqual(spokenCount, 0, "0 TTS calls when VoiceOver is running")
        XCTAssertEqual(announcements.count, 2, "exactly 1 announcement per cue")
        XCTAssertEqual(announcements[0].1, .polite)
        XCTAssertEqual(announcements[1].1, .assertive)
    }

    func testUndoAfterShorterReplannedRouteRebasesProgressWithoutJumpOrEarlyArrival() throws {
        controller.directions(to: cafe)
        controller.startNav()
        controller.scrubDemoProgress(50.0)
        XCTAssertEqual(try XCTUnwrap(navigation).walk.progressM, 50.0, accuracy: 0.01)

        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)

        // Simulate session returning a shorter 35 m route on Undo (e.g. replanned from a closer origin).
        session.guidanceOverrideJSON = """
        {"cumulative_m":[0.0,35.0],
         "points":[{"level":1,"xyz":[0.0,0.0,0.0]},{"level":1,"xyz":[35.0,0.0,0.0]}],
         "steps":[
          {"instruction":{"ja":"出発","en":"Start"},"maneuver":"start","distance_m":0.0,"cumulative_m":0.0,"level_id":"level-1f"},
          {"instruction":{"ja":"到着","en":"Arrive"},"maneuver":"arrive","distance_m":35.0,"cumulative_m":35.0,"level_id":"level-1f"}],
         "summary":{"distance_m":35.0,"duration_s":30.0,"level_ids":["level-1f"],"gates":0,"outdoor_m":0.0,"step_free":false}}
        """

        controller.undoEndNav()
        let restored = try XCTUnwrap(navigation)
        XCTAssertEqual(restored.walk.totalM, 35.0, accuracy: 0.01)
        XCTAssertEqual(restored.walk.progressM, 0.0, accuracy: 0.01, "shorter replanned route must rebase progress to 0.0 instead of jumping to 50 m")
        XCTAssertFalse(restored.arrived, "shorter replanned route must not falsely mark trip as arrived")
    }

    func testUndoAbortsCleanlyWhenReplanFailsAndStaysInBrowse() throws {
        controller.directions(to: cafe)
        controller.startNav()
        for _ in 0..<8 {
            controller.tick(0.25)
        }
        controller.endNav()
        XCTAssertEqual(controller.state.phase, .browse)

        session.noRouteRefused = true
        controller.undoEndNav()

        XCTAssertEqual(controller.state.phase, .browse, "failed Undo re-plan must remain in browse instead of half-restoring navigation")
        let toast = try XCTUnwrap(controller.state.toast)
        XCTAssertEqual(toast.text, Str.noRouteGeneric)
        XCTAssertNil(toast.action, "error toast must not keep Undo action")

        // Subsequent Undo calls must be a no-op since snapshot was cleared.
        session.noRouteRefused = false
        controller.undoEndNav()
        XCTAssertEqual(controller.state.phase, .browse)
    }

    func testUndoClearsPoiSelectionAndReplansFromResolvedOrigin() throws {
        controller.directions(to: cafe)
        controller.startNav()
        controller.scrubDemoProgress(25.0)
        XCTAssertEqual(controller.state.here?.xyz[1] ?? -1.0, 25.0, accuracy: 0.01)

        controller.endNav()
        controller.selectPoi(cafe.poiId)
        if case .detail = controller.state.phase {
            // expected
        } else {
            XCTFail("expected .detail after tapping POI during undo window")
        }

        let clearSelectionBefore = map.count("map.clear_selection")
        controller.undoEndNav()

        let restored = try XCTUnwrap(navigation)
        XCTAssertGreaterThan(map.count("map.clear_selection"), clearSelectionBefore, "Undo must clear POI selection highlight on map")
        let fromPayload = try XCTUnwrap(session.last("route.plan")?.object("from"))
        XCTAssertEqual(fromPayload.double("x") ?? -1.0, 0.0, accuracy: 0.01, "Demo Walk Undo must re-plan from original resolved origin (0,0)")
        XCTAssertEqual(fromPayload.double("y") ?? -1.0, 0.0, accuracy: 0.01, "Demo Walk Undo must re-plan from original resolved origin (0,0)")
        XCTAssertEqual(restored.walk.progressM, 25.0, accuracy: 0.01)
    }

    // MARK: Route freshness and replacement (audit findings 1, 2, 4)

    private var elevatorBGuidanceJSON: String { guidanceJSON.replacingOccurrences(of: "Turn right, walk 40 m", with: "Take elevator B") }

    func testAFloorTheCoreCannotPlaceTheTravellerOnLeavesTheMapAndOpensTheFixSheet() throws {
        controller.directions(to: cafe)
        controller.startNav()
        let before = try XCTUnwrap(navigation)
        session.confirmFloorErrorCode = "no_node_nearby"

        controller.confirmFloor("level-b1f")

        XCTAssertEqual(session.count("nav.confirm_floor"), 1)
        XCTAssertFalse(map.calls.contains { $0.method == "map.set_floor" && ($0.payload?["level_id"] as? String) == "level-b1f" })
        XCTAssertTrue(controller.state.fixSheetOpen)
        XCTAssertEqual(navigation?.plan, before.plan)
    }

    func testAStalePreviewTheCoreRefusesDoesNotStartNavigation() {
        controller.directions(to: cafe, profile: .stepFree)
        session.navStartJSON = #"{"nav":null,"outcome":"step_free_blocked_by_outage","refusal":{},"route_revision":2}"#
        controller.startNav()

        XCTAssertEqual(session.count("nav.start"), 1)
        XCTAssertNil(navigation)
        XCTAssertNotNil(preview)
        XCTAssertEqual(controller.state.toast?.text, Str.stepFreeBlockedNav)
    }

    func testAStalePreviewTheCoreReplansStartsOnTheNewGuidance() throws {
        controller.directions(to: cafe, profile: .stepFree)
        session.navStartJSON = #"{"nav":null,"outcome":"route","guidance":\#(elevatorBGuidanceJSON),"route_revision":3}"#
        controller.startNav()

        let started = try XCTUnwrap(navigation)
        XCTAssertEqual(started.plan.guidance?.steps[2].instruction.en, "Take elevator B")
        XCTAssertEqual(started.routeRevision, 3)
    }

    func testASilentRerouteOnAFixReplacesTheGuidanceEveryViewReads() throws {
        controller.directions(to: cafe)
        session.navStartJSON = #"{"nav":null,"route_revision":1}"#
        controller.startNav()
        session.navStartJSON = nil
        XCTAssertEqual(navigation?.routeRevision, 1)

        session.scrubExtraJSON = #","route_revision":2,"guidance":\#(elevatorBGuidanceJSON)"#
        controller.navStepNext()

        let after = try XCTUnwrap(navigation)
        XCTAssertEqual(after.routeRevision, 2)
        XCTAssertEqual(after.plan.guidance?.steps[2].instruction.en, "Take elevator B")
        XCTAssertEqual(session.count("nav.guidance"), 0)
    }

    func testARevisionThatMovedElsewhereIsCaughtUpThroughNavGuidance() throws {
        controller.directions(to: cafe)
        session.navStartJSON = #"{"nav":null,"route_revision":1}"#
        controller.startNav()
        session.navStartJSON = nil

        // An overlay refresh replaced the route; this fix only reports the new revision.
        session.navGuidanceJSON = #"{"guidance":\#(elevatorBGuidanceJSON),"route_revision":4}"#
        session.scrubExtraJSON = #","route_revision":4"#
        controller.navStepNext()

        XCTAssertEqual(session.count("nav.guidance"), 1)
        let after = try XCTUnwrap(navigation)
        XCTAssertEqual(after.routeRevision, 4)
        XCTAssertEqual(after.plan.guidance?.steps[2].instruction.en, "Take elevator B")
    }

    // MARK: Withdrawn guidance (ADR-05: no step-free detour left)

    private let blockedNavJSON = #"{"seq":90,"fence":{"package_generation":1,"overlay_revision":2},"mode":"live","phase":{"kind":"blocked","step_free":true},"confidence":"high","banner":{"glyph":"warning","approximate":false,"primary":{"text":"Step-free route is blocked. Ask station staff for assistance","lang":"en"},"tone":"attention","anchors":[null,null]},"hud":{"remaining_m":0.0,"remaining_s":0.0,"progress":0.0,"floor_changes_left":0,"strip":[],"strip_at":0.0},"prompt":{"kind":"step_free_blocked"},"cues":[],"step_index":0,"step_count":0,"progress_m":0.0,"locale":"en","voice":"mute"}"#

    private func startStepFree() {
        controller.directions(to: cafe, profile: .stepFree)
        session.navStartJSON = #"{"nav":null,"route_revision":1}"#
        controller.startNav()
        session.navStartJSON = nil
        XCTAssertEqual(navigation?.routeRevision, 1)
    }

    /// Both lifts closed through an overlay refresh this controller never read: the core withdrew the route at `revision`.
    private func withdrawUnseen(revision: Int) {
        session.navStateOverrideJSON = blockedNavJSON
        session.navGuidanceJSON = #"{"guidance":null,"route_revision":\#(revision)}"#
        session.navTickExtraJSON = #","route_revision":\#(revision)"#
        session.fixExtraJSON = #","route_revision":\#(revision)"#
        // As the core answers then: no step to page to, no route to scrub along or measure progress on.
        session.noActiveRoute = true
    }

    private func assertBlockedWithoutRoute(revision: Int64, destination: RouteEndpoint, file: StaticString = #filePath, line: UInt = #line) throws {
        let blocked = try XCTUnwrap(navigation, file: file, line: line)
        XCTAssertNil(blocked.plan.guidance, "no stale steps or directions", file: file, line: line)
        XCTAssertNil(blocked.progress, "no progress along the withdrawn route", file: file, line: line)
        XCTAssertEqual(blocked.routeRevision, revision, file: file, line: line)
        XCTAssertFalse(blocked.walk.playing, "the walk stops on the withdrawn route", file: file, line: line)
        XCTAssertFalse(blocked.arrived, "never shown as arrived", file: file, line: line)
        XCTAssertEqual(blocked.nav?.phase.isBlocked, true, file: file, line: line)
        XCTAssertEqual(blocked.nav?.prompt?.kind, "step_free_blocked", file: file, line: line)
        XCTAssertEqual(blocked.destination, destination, file: file, line: line)
    }

    func testARejectedStepAndScrubAfterAMissedBlockingReplyCatchUpOnTheNextTick() throws {
        startStepFree()
        let destination = try XCTUnwrap(navigation).destination
        controller.setPlaying(true)
        withdrawUnseen(revision: 5)
        let scrubs = session.count("position.scrub")
        let ticks = session.count("nav.tick")

        // The core refuses to page a blocked trip: nothing it said is applied yet.
        controller.navStepNext()
        XCTAssertEqual(session.count("nav.step_through.next"), 1)
        XCTAssertEqual(session.count("nav.guidance"), 0)
        XCTAssertEqual(navigation?.walk.playing, true)

        // The playing walk's scrub finds no route; the controller catches up instead of walking on.
        controller.tick(1.0)
        XCTAssertEqual(session.count("position.scrub"), scrubs + 1)
        XCTAssertEqual(session.count("nav.tick"), ticks + 1)
        XCTAssertEqual(session.count("nav.guidance"), 1)
        try assertBlockedWithoutRoute(revision: 5, destination: destination)

        // Later ticks, steps and taps at the same revision neither catch up again nor revive the route.
        controller.navStepNext()
        controller.tick(1.0)
        controller.setPlaying(true)
        controller.tick(1.0)
        XCTAssertEqual(session.count("nav.guidance"), 1)
        XCTAssertEqual(session.count("position.scrub"), scrubs + 1, "a stopped walk scrubs no more")
        try assertBlockedWithoutRoute(revision: 5, destination: destination)
    }

    func testAFixAfterAMissedBlockingReplyWithdrawsTheRouteUntilAFixReopensOne() throws {
        controller.directions(to: cafe, profile: .stepFree)
        controller.startNav()
        let destination = try XCTUnwrap(navigation).destination
        pinByHand()
        XCTAssertNotNil(navigation?.progress)
        withdrawUnseen(revision: 5)

        // A fix succeeds on a blocked trip: it carries the revision, and no `route_progress`.
        pinByHand()
        XCTAssertEqual(session.count("nav.guidance"), 1)
        try assertBlockedWithoutRoute(revision: 5, destination: destination)
        pinByHand()
        XCTAssertEqual(session.count("nav.guidance"), 1)
        try assertBlockedWithoutRoute(revision: 5, destination: destination)

        // A fix where a route opens again: the core replans and measures the fix along the new route.
        session.noActiveRoute = false
        session.navStateOverrideJSON = nil
        session.fixExtraJSON = #","route_revision":6,"guidance":\#(guidanceJSON)"#
        pinByHand()
        let resumed = try XCTUnwrap(navigation)
        XCTAssertEqual(session.count("nav.guidance"), 1)
        XCTAssertEqual(resumed.routeRevision, 6)
        XCTAssertNotNil(resumed.plan.guidance)
        XCTAssertEqual(try XCTUnwrap(resumed.progress).progressM, 42, accuracy: 1e-9)
        XCTAssertNotEqual(resumed.nav?.phase.isBlocked, true)
        controller.setPlaying(true)
        XCTAssertEqual(navigation?.walk.playing, true, "a replacement route can be walked again")
    }

    /// A fix the traveller gives themselves: a pin dropped on the map.
    private func pinByHand() {
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"#
        controller.armTeleport()
        controller.onMapTap(x: 10, y: 20)
    }

    func testAHeartbeatTickCatchesUpOnAWithdrawnRoute() {
        startStepFree()
        controller.setPlaying(false)
        session.navStateOverrideJSON = blockedNavJSON
        session.navGuidanceJSON = #"{"guidance":null,"route_revision":7}"#
        session.navTickExtraJSON = #","route_revision":7"#

        controller.tick(1.0)

        XCTAssertEqual(session.count("nav.tick"), 1)
        XCTAssertEqual(session.count("nav.guidance"), 1)
        XCTAssertNil(navigation?.plan.guidance)
        XCTAssertEqual(navigation?.routeRevision, 7)
    }

    func testTryAgainOnABlockedTripReportsTheRefusalThenAdoptsTheDetour() throws {
        startStepFree()
        session.navStateOverrideJSON = blockedNavJSON
        session.navGuidanceJSON = #"{"guidance":null,"route_revision":5}"#
        session.scrubExtraJSON = #","route_revision":5"#
        controller.navStepNext()
        XCTAssertNil(navigation?.plan.guidance)

        session.navRerouteAcceptJSON = #"{"nav":\#(blockedNavJSON),"outcome":"step_free_blocked_by_outage","refusal":{"blocking_asset_ids":["ev-a","ev-b"]},"route_revision":5}"#
        controller.acceptReroute()
        XCTAssertNil(navigation?.plan.guidance)
        XCTAssertEqual(controller.state.toast?.text, Str.stepFreeBlockedNav)

        // A lift reopened: the retry finds the detour, which replaces the block.
        session.navStateOverrideJSON = nil
        session.navRerouteAcceptJSON = nil
        session.scrubExtraJSON = ""
        controller.acceptReroute()
        let resumed = try XCTUnwrap(navigation)
        XCTAssertNotNil(resumed.plan.guidance)
        XCTAssertEqual(resumed.nav?.phase.isBlocked, false)
        XCTAssertEqual(session.count("nav.guidance"), 1)
    }
}
