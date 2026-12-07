import XCTest
@testable import StaNavi

final class HonestyAndControlsTests: XCTestCase {

    private final class HonestyFakeSession: JSONCaller {
        var calls: [(method: String, payload: [String: Any]?)] = []
        var seq: Int64 = 1
        var nextZoneAmbiguous = false
        var nextRelocated = false
        var nextAccuracyM = 1.5
        var nextFloorLocked = true
        var nextFloorConfidence = 0.96

        func call(_ method: String, _ payload: String) throws -> String {
            let parsed = payload.isEmpty ? nil : (try? JSONSerialization.jsonObject(with: Data(payload.utf8)) as? [String: Any])
            calls.append((method: method, payload: parsed))
            switch method {
            case "search.categories":
                return """
                {"fence":{"package_generation":1,"overlay_revision":0},"has_zones":true,"chips":[{"id":"food","label":{"ja":"グルメ","en":"Food"},"icon_id":"shop","count":2}],"categories":[]}
                """
            case "search.query":
                return """
                {"fence":{"package_generation":1,"overlay_revision":0},"hits":[
                    {"poi_id":"poi-z","level_id":"level-1f","category":"food","name":{"ja":"ぜっと店","en":"Zeta Cafe"},"walk_s":90.0,"walk_m":110.0,"zone_relation":"same_zone"},
                    {"poi_id":"poi-a","level_id":"level-1f","category":"food","name":{"ja":"あさひ店","en":"Alpha Bakery"},"walk_s":240.0,"walk_m":300.0,"zone_relation":"same_zone"}
                ]}
                """
            case "position.pin", "position.quick_pick":
                seq += 1
                return """
                {"estimate":{"seq":\(seq),"tier":"manual","xyz":[10.0,20.0,0.0],"level_id":"level-1f","floor_short_name":"1F","accuracy_m":\(nextAccuracyM),"floor_locked":\(nextFloorLocked),"floor_confidence":\(nextFloorConfidence),"relocated":\(nextRelocated),"zone_ambiguous":\(nextZoneAmbiguous)}}
                """
            case "position.confirm_zone":
                seq += 1
                return """
                {"estimate":{"seq":\(seq),"tier":"manual","xyz":[10.0,20.0,0.0],"level_id":"level-1f","floor_short_name":"1F","accuracy_m":1.2,"floor_locked":true,"floor_confidence":0.99,"relocated":true,"zone_ambiguous":false}}
                """
            case "position.confirm_floor":
                seq += 1
                return """
                {"estimate":{"seq":\(seq),"tier":"manual","xyz":[10.0,20.0,0.0],"level_id":"level-2f","floor_short_name":"2F","accuracy_m":1.2,"floor_locked":true,"floor_confidence":0.99,"relocated":false,"zone_ambiguous":false}}
                """
            case "position.quick_picks":
                return """
                {"picks":[{"kind":"gate","node_id":100,"level_id":"level-1f","poi_id":"poi-exit","label_ja":"北改札","label_en":"North Gate"}]}
                """
            case "position.reset":
                return "{}"
            case "route.plan":
                return """
                {"outcome":"route","duration_s":60.0,"distance_m":72.0,"step_free":true,"guidance":{"total_m":72.0,"points":[{"xyz":[0.0,0.0,0.0],"level":0},{"xyz":[72.0,0.0,0.0],"level":0}],"cumulative_m":[0.0,72.0],"steps":[{"level_id":"level-1f","distance_m":72.0,"instruction":{"ja":"直進","en":"Go straight"}}]}}
                """
            case "route.clear":
                return """
                {"fence":{"package_generation":1,"overlay_revision":0}}
                """
            default:
                return "{}"
            }
        }
    }

    private func makeController(session: HonestyFakeSession, map: FakeMap) throws -> StationController {
        var clock: Int64 = 1_000
        let controller = StationController(
            session: session,
            now: {
                clock += 500
                return clock
            }
        )
        controller.map = map
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .en
        )
        return controller
    }

    func testEstimateDecodesAllPRF9FieldsCleanly() throws {
        let raw = """
        {"seq":7,"tier":"radio","xyz":[1.0,2.0,0.0],"level_id":"level-1f","floor_short_name":"1F","accuracy_m":11.5,"heading_deg":45.0,"floor_locked":false,"floor_confidence":0.52,"relocated":true,"suggested_level_id":"level-2f","zone_ambiguous":true}
        """
        let est = try KnzJSON.decode(Estimate.self, raw)
        XCTAssertEqual(est.seq, 7)
        XCTAssertEqual(est.tier, "radio")
        XCTAssertEqual(est.accuracyM, 11.5, accuracy: 1e-6)
        XCTAssertFalse(est.floorLocked)
        XCTAssertEqual(est.floorConfidence, 0.52, accuracy: 1e-6)
        XCTAssertTrue(est.relocated)
        XCTAssertEqual(est.suggestedLevelId, "level-2f")
        XCTAssertTrue(est.zoneAmbiguous)
        XCTAssertEqual(PositionStatus.of(est), .ambiguous)
    }

    func testNoPositionHidesWalkingTimesSortsByNameAsksForStartAndLocateOpensDialog() throws {
        let session = HonestyFakeSession()
        let map = FakeMap()
        let controller = try makeController(session: session, map: map)

        controller.clearPosition()
        XCTAssertEqual(controller.state.positionStatus, .none)
        XCTAssertFalse(controller.state.canUseCurrentLocation)
        XCTAssertNil(controller.state.here)
        XCTAssertTrue(session.calls.contains(where: { $0.method == "position.reset" }))

        // Category query omits rank_by_walking, strips walking times, and sorts by localized name.
        let foodChip = CategoryChip(id: "food", label: L10n("グルメ", "Food"), iconId: "shop", count: 2)
        controller.openCategory(foodChip)
        let catPayload = try XCTUnwrap(session.calls.last(where: { $0.method == "search.query" })?.payload)
        XCTAssertNil(catPayload["rank_by_walking"])
        let catResults = try XCTUnwrap(controller.state.phase.results)
        XCTAssertEqual(catResults.results.map(\.poiId), ["poi-a", "poi-z"])
        XCTAssertTrue(catResults.results.allSatisfy { $0.walkS == nil && $0.walkM == nil && $0.walkMinutes == nil })

        // Search query omits rank_by_walking, strips walking times, and sorts by name.
        controller.openSearch()
        controller.setQuery("cafe")
        let searchPayload = try XCTUnwrap(session.calls.last(where: { $0.method == "search.query" })?.payload)
        XCTAssertNil(searchPayload["rank_by_walking"])
        if case .search(_, let searchResults, _) = controller.state.phase {
            XCTAssertEqual(searchResults.map(\.poiId), ["poi-a", "poi-z"])
            XCTAssertTrue(searchResults.allSatisfy { $0.walkMinutes == nil })
        } else {
            XCTFail("expected search phase")
        }

        // Route preview asks for start point rather than silently routing from homePoiId.
        let plansBefore = session.calls.filter { $0.method == "route.plan" }.count
        let cafe = try XCTUnwrap(controller.state.pois.first { $0.poiId == "poi-cafe" })
        controller.directions(to: cafe)
        let preview = try XCTUnwrap(controller.state.phase.preview)
        XCTAssertTrue(preview.needsOrigin)
        XCTAssertNil(preview.selected)
        XCTAssertEqual(session.calls.filter { $0.method == "route.plan" }.count, plansBefore)

        // Locate with no position opens the No-position dialog instead of flying.
        let flyBefore = map.count("map.fly_to")
        controller.locate()
        XCTAssertTrue(controller.state.noPositionDialogOpen)
        XCTAssertEqual(map.count("map.fly_to"), flyBefore)

        // Opening Fix Sheet and picking a quick pick fixes position and automatically replans Preview.
        controller.openFixSheet()
        XCTAssertFalse(controller.state.noPositionDialogOpen)
        XCTAssertTrue(controller.state.fixSheetOpen)
        XCTAssertEqual(controller.state.quickPicks.count, 1)
        controller.applyQuickPick(controller.state.quickPicks[0])
        XCTAssertNotNil(controller.state.here)
        XCTAssertFalse(controller.state.fixSheetOpen)
        let replanned = try XCTUnwrap(controller.state.phase.preview)
        XCTAssertFalse(replanned.needsOrigin)
        XCTAssertGreaterThan(session.calls.filter { $0.method == "route.plan" }.count, plansBefore)
    }

    func testZoneAmbiguousConfirmZoneAndRelocatedFadeWorkCleanly() throws {
        let session = HonestyFakeSession()
        let map = FakeMap()
        session.nextZoneAmbiguous = true
        session.nextRelocated = false
        let controller = try makeController(session: session, map: map)

        XCTAssertEqual(controller.state.positionStatus, .ambiguous)
        XCTAssertEqual(controller.state.here?.zoneAmbiguous, true)
        XCTAssertEqual(controller.state.relocatedSeq, 0)

        controller.openZoneDialog()
        XCTAssertTrue(controller.state.zoneDialogOpen)

        controller.confirmZone(paid: true)
        let zonePayload = try XCTUnwrap(session.calls.last(where: { $0.method == "position.confirm_zone" })?.payload)
        XCTAssertEqual(zonePayload["paid"] as? Bool, true)
        XCTAssertFalse(controller.state.zoneDialogOpen)
        XCTAssertEqual(controller.state.here?.zoneAmbiguous, false)
        XCTAssertEqual(controller.state.positionStatus, .locked)
        XCTAssertEqual(controller.state.relocatedSeq, 1)
        XCTAssertEqual(controller.state.toast?.text, Str.zoneConfirmedToast)
    }

    func testCompassVisibilityAndMapResetNorthWorkIn2DAnd3D() throws {
        let session = HonestyFakeSession()
        let map = FakeMap()
        let controller = try makeController(session: session, map: map)

        XCTAssertFalse(StationController.isCompassVisible(azimuthRad: 0.0, is3D: false))
        XCTAssertFalse(StationController.isCompassVisible(azimuthRad: 0.04, is3D: false))
        XCTAssertTrue(StationController.isCompassVisible(azimuthRad: 0.1, is3D: false))
        XCTAssertFalse(StationController.isCompassVisible(azimuthRad: StationController.restAzimuth3D, is3D: true))
        XCTAssertTrue(StationController.isCompassVisible(azimuthRad: StationController.restAzimuth3D + 0.1, is3D: true))

        controller.onGestureAzimuthDelta(0.7)
        XCTAssertTrue(StationController.isCompassVisible(azimuthRad: controller.state.cameraAzimuthRad, is3D: false))

        controller.resetNorth()
        XCTAssertEqual(map.count("map.reset_north"), 1)
        XCTAssertEqual(controller.state.cameraAzimuthRad, 0.0, accuracy: 1e-6)
        XCTAssertEqual(controller.state.toast?.text, Str.northUpShort)

        controller.setMapMode(threeD: true)
        controller.onGestureAzimuthDelta(0.9)
        controller.resetNorth()
        XCTAssertEqual(map.count("map.reset_north"), 2)
        XCTAssertEqual(controller.state.cameraAzimuthRad, StationController.restAzimuth3D, accuracy: 1e-6)
    }

    func testResetNorthAfterATiltGestureInto3DRestsAtThe3DAzimuthAndHidesTheCompass() throws {
        let session = HonestyFakeSession()
        let map = FakeMap()
        let controller = try makeController(session: session, map: map)

        // Plan view by the button; a two-finger tilt then took the map into 3D and a twist turned it.
        controller.onGestureAzimuthDelta(0.6)
        controller.resetNorth(is3D: true)
        XCTAssertEqual(controller.state.cameraAzimuthRad, StationController.restAzimuth3D, accuracy: 1e-6)
        XCTAssertFalse(StationController.isCompassVisible(azimuthRad: controller.state.cameraAzimuthRad, is3D: true))

        // The controller now knows the map is in 3D: a later reset rests there too.
        controller.onGestureAzimuthDelta(0.6)
        controller.resetNorth()
        XCTAssertEqual(controller.state.cameraAzimuthRad, StationController.restAzimuth3D, accuracy: 1e-6)
        XCTAssertEqual(map.count("map.reset_north"), 2)
    }

    func testResetNorthWhileNavigatingKeepsFollowingNorthUpUntilRecentred() throws {
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, now: { 1_000 })
        controller.map = map
        controller.load(
            info: try KnzJSON.decode(PackageInfo.self, packageInfoJSON),
            pois: try KnzJSON.decode([Poi].self, poisJSON),
            lang: .ja
        )
        let cafe = try XCTUnwrap(controller.state.pois.first { $0.poiId == "poi-cafe" })
        controller.directions(to: cafe)
        controller.startNav()
        for _ in 0..<200 { controller.tick(0.2) } // round the corner, heading east
        XCTAssertNotNil(map.last("map.fly_to")?.double("azimuth_rad"), "heading-up follow sends a bearing")

        controller.resetNorth(is3D: true)
        let northUp = try XCTUnwrap(controller.state.phase.navigation)
        XCTAssertTrue(northUp.following, "the camera still follows the traveller")
        XCTAssertFalse(northUp.headingUp)
        XCTAssertEqual(controller.state.cameraAzimuthRad, StationController.restAzimuth3D, accuracy: 1e-6)

        let flights = map.count("map.fly_to")
        for _ in 0..<3 { controller.tick(0.2) }
        XCTAssertGreaterThan(map.count("map.fly_to"), flights, "following carries on")
        let follow = try XCTUnwrap(map.last("map.fly_to"))
        XCTAssertNil(follow.double("azimuth_rad"), "no snap back to the walking direction")
        XCTAssertEqual(follow.bool("follow"), true)

        controller.setFollowing(true)
        XCTAssertEqual(controller.state.phase.navigation?.headingUp, true)
        XCTAssertNotNil(map.last("map.fly_to")?.double("azimuth_rad"), "recentre restores heading-up")
    }

    func testClearLocationAsksForConfirmationBeforeDroppingTheFix() throws {
        let session = HonestyFakeSession()
        let map = FakeMap()
        let controller = try makeController(session: session, map: map)
        controller.openFixSheet()

        controller.requestClearPosition()
        XCTAssertTrue(controller.state.clearPositionConfirmOpen)
        XCTAssertFalse(controller.state.fixSheetOpen, "the confirmation replaces the fix sheet")
        XCTAssertNotNil(controller.state.here, "nothing is cleared before confirming")

        controller.dismissClearPositionConfirm()
        XCTAssertFalse(controller.state.clearPositionConfirmOpen)
        XCTAssertNotNil(controller.state.here)
        XCTAssertFalse(session.calls.contains(where: { $0.method == "position.reset" }))

        controller.requestClearPosition()
        controller.confirmClearPosition()
        XCTAssertFalse(controller.state.clearPositionConfirmOpen)
        XCTAssertNil(controller.state.here)
        XCTAssertEqual(controller.state.positionStatus, .none)
        XCTAssertTrue(session.calls.contains(where: { $0.method == "position.reset" }))
    }
}
