import XCTest
@testable import StaNavi

final class DemoWalkTests: XCTestCase {
    func testWalksAtPaceTimesSpeedAndStopsAtTheDestination() {
        var walk = DemoWalk(totalM: 10, playing: true, speed: 2)
        walk = walk.advance(0.1)
        XCTAssertEqual(walk.progressM, 0.26, accuracy: 1e-9)
        for _ in 0..<100 { walk = walk.advance(0.2) }
        XCTAssertEqual(walk.progressM, 10, accuracy: 1e-9)
        XCTAssertTrue(walk.arrived)
        XCTAssertFalse(walk.playing)
    }

    func testAZeroLengthWalkHasArrivedAndStopsPlaying() {
        let walk = DemoWalk(totalM: 0, playing: true)
        XCTAssertTrue(walk.arrived)
        let next = walk.advance(0.1)
        XCTAssertTrue(next.arrived)
        XCTAssertFalse(next.playing)
        XCTAssertEqual(next.advance(0.1), next)
    }

    func testPausedLateOrBrokenFramesDoNotMoveTheTravellerFar() {
        let paused = DemoWalk(totalM: 100, playing: false)
        XCTAssertEqual(paused.advance(1), paused)
        let playing = DemoWalk(totalM: 100, playing: true)
        XCTAssertEqual(playing.advance(30).progressM, DemoWalk.walkMps * DemoWalk.maxStepS, accuracy: 1e-9)
        XCTAssertEqual(playing.advance(.nan), playing)
        XCTAssertEqual(playing.advance(-1), playing)
        XCTAssertEqual(playing.withSpeed(100).speed, DemoWalk.maxSpeed)
    }
}

final class RouteGeometryTests: XCTestCase {
    private var guidance: Guidance!

    override func setUpWithError() throws {
        guidance = try KnzJSON.decode(Guidance.self, guidanceJSON)
    }

    func testHeadingFollowsTheSegmentUnderfoot() throws {
        XCTAssertEqual(try XCTUnwrap(RouteGeometry.headingDeg(guidance, at: 10)), 0, accuracy: 1e-9)
        // At the corner the zero-length segment has no direction: the next one decides.
        XCTAssertEqual(try XCTUnwrap(RouteGeometry.headingDeg(guidance, at: 30)), 90, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(RouteGeometry.headingDeg(guidance, at: 69)), 90, accuracy: 1e-9)
    }

    func testARouteThatOnlyGoesUpHasNoHeading() throws {
        let lift = try KnzJSON.decode(Guidance.self, #"{"cumulative_m":[0,6],"points":[{"level":0,"xyz":[1,1,0]},{"level":1,"xyz":[1,1,6]}]}"#)
        XCTAssertNil(RouteGeometry.headingDeg(lift, at: 0))
    }

    func testStepsAdvanceAsTheirEndsArePassed() {
        XCTAssertEqual(RouteGeometry.step(guidance, at: 0), 1)
        XCTAssertEqual(RouteGeometry.step(guidance, at: 30), 2)
        XCTAssertEqual(RouteGeometry.step(guidance, at: 70), 3)
    }
}

final class FormatTests: XCTestCase {
    func testHudNumbersReadAsTheWebPrototypePrintsThem() {
        XCTAssertEqual(Format.metres(186.4), "186 m")
        XCTAssertEqual(Format.metres(1234), "1.2 km")
        XCTAssertEqual(Format.remaining(190, .ja), "残り 3分")
        XCTAssertEqual(Format.remaining(190, .en), "3 min")
        XCTAssertEqual(Format.remaining(20, .ja), "1分未満")
        XCTAssertTrue(Format.arrival(nowMs: 0, remainingS: 60, .ja).hasSuffix(" 着"))
        XCTAssertTrue(Format.arrival(nowMs: 0, remainingS: 60, .en).hasPrefix("arrive "))
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = TimeZone(identifier: "UTC")!
        XCTAssertEqual(Format.arrival(nowMs: 0, remainingS: 3_725, .en, calendar: utc), "arrive 1:02")
    }

    func testRouteSummaryFormatsFloorsTimeDistanceAndOptionalGates() throws {
        let floors = ["level-1f": "1F", "level-1f-east": "1F", "level-b2f": "B2F"]
        let floorName = { (id: String?) -> String in id.flatMap { floors[$0] } ?? "—" }

        let noGates = try KnzJSON.decode(
            RoutePlan.self,
            #"{"outcome":"route","distance_m":180,"duration_s":180,"profile":"fastest","guidance":{"summary":{"distance_m":180,"duration_s":180,"level_ids":["level-1f","level-1f-east","level-b2f"],"gates":0,"outdoor_m":0,"step_free":false}}}"#
        )
        XCTAssertEqual(Format.routeSummary(noGates, floorName: floorName, .ja), "1F → B2F · 3分 · 180 m")
        XCTAssertEqual(Format.routeSummary(noGates, floorName: floorName, .en), "1F → B2F · 3 min · 180 m")

        let oneGate = try KnzJSON.decode(
            RoutePlan.self,
            #"{"outcome":"route","distance_m":180,"duration_s":180,"profile":"fastest","guidance":{"summary":{"distance_m":180,"duration_s":180,"level_ids":["level-1f","level-b2f"],"gates":1,"outdoor_m":0,"step_free":false}}}"#
        )
        XCTAssertEqual(Format.routeSummary(oneGate, floorName: floorName, .ja), "1F → B2F · 3分 · 180 m · 改札通過")
        XCTAssertEqual(Format.routeSummary(oneGate, floorName: floorName, .en), "1F → B2F · 3 min · 180 m · 1 ticket gate")

        let multiGates = try KnzJSON.decode(
            RoutePlan.self,
            #"{"outcome":"route","distance_m":240,"duration_s":240,"profile":"fastest","guidance":{"summary":{"distance_m":240,"duration_s":240,"level_ids":["level-1f","level-b2f"],"gates":2,"outdoor_m":0,"step_free":false}}}"#
        )
        XCTAssertEqual(Format.routeSummary(multiGates, floorName: floorName, .ja), "1F → B2F · 4分 · 240 m · 改札 2か所")
        XCTAssertEqual(Format.routeSummary(multiGates, floorName: floorName, .en), "1F → B2F · 4 min · 240 m · 2 ticket gates")
    }
}

final class CoreModelsTests: XCTestCase {
    func testPackageInfoAndGuidanceParseAndIgnoreFieldsTheyDoNotKnow() throws {
        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        XCTAssertEqual(info.name.get(.en), "Test Station")
        XCTAssertEqual(info.floors.map(\.shortName), ["B1F", "1F"])
        XCTAssertEqual(info.levels.first?.floor, 0)
        let plan = try KnzJSON.decode(RoutePlan.self, #"{"outcome":"route","distance_m":70,"duration_s":60,"guidance":\#(guidanceJSON)}"#)
        XCTAssertTrue(plan.isRoute)
        XCTAssertEqual(try XCTUnwrap(plan.guidance).totalM, 70, accuracy: 1e-9)
        XCTAssertEqual(plan.guidance?.steps[2].instruction.get(.ja), "右に曲がり40m進む")
        XCTAssertEqual(plan.guidance?.steps[2].stepFree, true, "a missing step_free defaults to true, as in the core")
    }

    func testPoisDefaultWhatTheyLeaveOut() throws {
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        XCTAssertEqual(pois.map(\.poiId), ["poi-cafe", "poi-exit", "poi-staff"])
        XCTAssertTrue(pois[2].hidden)
        XCTAssertNil(pois[2].nodeId)
        XCTAssertEqual(pois[2].xyz, [])
    }

    func testL10nFallsBackAndNamesTheOtherLanguage() {
        let both = L10n("改札", "Gate")
        XCTAssertEqual(both.other(.ja), "Gate")
        XCTAssertNil(L10n("1F", "1F").other(.ja))
        XCTAssertEqual(L10n("", "only").get(.ja), "only")
    }

    func testPayloadsAreJSONObjectsOrEmpty() throws {
        XCTAssertEqual(KnzJSON.encode(nil), "")
        XCTAssertEqual(KnzJSON.encode([:]), "{}")
        let decoded = try JSONSerialization.jsonObject(with: Data(KnzJSON.encode(["select": true, "x_pt": 1.5]).utf8)) as? [String: Any]
        XCTAssertEqual(decoded?["select"] as? Bool, true)
        XCTAssertEqual(decoded?["x_pt"] as? Double, 1.5)
    }

    func testKnzErrorsCarryTheLibrarysCode() {
        let error = KnzError(status: KnzError.errorStatus, json: Data(#"{"code":"unknown_poi","message":"no such poi"}"#.utf8))
        XCTAssertEqual(error.code, "unknown_poi")
        XCTAssertEqual(error.errorDescription, "unknown_poi: no such poi")
        XCTAssertEqual(KnzError(status: KnzError.panicStatus, json: Data()).code, "panic")
    }

    func testMarkerRecordsComeApartFromTheCatalogLabels() throws {
        // Markers lead the records: a floor-change bubble, a selected result pin, and a designated pin, then a catalog label.
        let records = [
            MapFrame.LabelAnchor(labelId: 2, tier: MapFrame.markerTransitionNext, flags: MapFrame.labelMarker, x: 0, y: 0),
            MapFrame.LabelAnchor(labelId: 5, tier: MapFrame.markerResultPin, flags: MapFrame.labelMarker | MapFrame.labelSelected, x: 15, y: 25),
            MapFrame.LabelAnchor(labelId: 1, tier: MapFrame.markerDesignatedPoint, flags: MapFrame.labelMarker, x: 10, y: 20),
            MapFrame.LabelAnchor(labelId: 1, tier: 0, flags: MapFrame.labelSelected, x: 20, y: 40),
        ]
        let (labels, markers) = MapFrame.partition(records)
        XCTAssertEqual(markers.map(\.id), [2, 5, 1])
        XCTAssertEqual(markers.map(\.markerClass), [MapFrame.markerTransitionNext, MapFrame.markerResultPin, MapFrame.markerDesignatedPoint])
        XCTAssertTrue(markers[1].selected)
        XCTAssertFalse(markers[2].selected)
        XCTAssertEqual(markers[2].x, 10)
        XCTAssertEqual(markers[2].y, 20)
        XCTAssertEqual(labels.map(\.labelId), [1])
        XCTAssertTrue(try XCTUnwrap(labels.first).selected)
    }

    func testStaNaviIconResolvesCanonicalIdsAndFallbacks() {
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "poi_default_toilet"), "stanavi_toilet")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "map_floor_access_elevator"), "stanavi_elevator")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: nil, category: "locker"), "stanavi_locker")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "unknown_icon", category: nil), "stanavi_other")
    }
}
