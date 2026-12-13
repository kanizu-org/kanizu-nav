import Foundation
import XCTest
@testable import StaNavi

final class MySpotStoreTests: XCTestCase {

    func testEnforcesTenSpotsPerStationWithIndependentQuotasAndDuplicateUpdate() {
        let persistence = InMemoryMySpotPersistence()
        var seq = 0
        var clock: Int64 = 1_700_000_000_000
        let store = MySpotStore(
            persistence: persistence,
            now: {
                clock += 1
                return clock
            },
            idGenerator: {
                seq += 1
                return "spot-\(seq)"
            }
        )

        for i in 1...maxSpotsPerStation {
            let res = store.saveOrUpdate(
                stationId: "station-alpha",
                poiId: "poi-\(i)",
                levelId: "level-1f",
                eastM: Double(i) * 2.0,
                northM: Double(i) * -1.0,
                upM: 0.0,
                name: "Place \(i)"
            )
            if case .saved = res {
                // ok
            } else {
                XCTFail("Spot #\(i) should save")
            }
        }
        XCTAssertEqual(store.list(stationId: "station-alpha").count, maxSpotsPerStation)

        // 11th spot on the same station is rejected cleanly without dropping existing spots.
        let eleventh = store.saveOrUpdate(
            stationId: "station-alpha",
            poiId: "poi-11",
            levelId: "level-1f",
            eastM: 22.0,
            northM: -11.0,
            upM: 0.0,
            name: "Place 11"
        )
        XCTAssertEqual(eleventh, .limitReached(limit: maxSpotsPerStation))
        XCTAssertEqual(store.list(stationId: "station-alpha").count, maxSpotsPerStation)
        XCTAssertNil(store.findByPoi(stationId: "station-alpha", poiId: "poi-11"))
        XCTAssertNotNil(store.findByPoi(stationId: "station-alpha", poiId: "poi-1"))

        // Duplicate poiId updates in place rather than duplicating or hitting the limit.
        let updated = store.saveOrUpdate(
            stationId: "station-alpha",
            poiId: "poi-1",
            levelId: "level-b1f",
            eastM: 3.0,
            northM: 4.0,
            upM: -6.0,
            name: "Place 1 Updated"
        )
        if case .updated(let spot) = updated {
            XCTAssertEqual(spot.name, "Place 1 Updated")
        } else {
            XCTFail("Expected .updated for existing poiId")
        }
        XCTAssertEqual(store.list(stationId: "station-alpha").count, maxSpotsPerStation)

        // A different station gets its own 10-spot quota.
        for i in 1...maxSpotsPerStation {
            let res = store.saveOrUpdate(
                stationId: "station-beta",
                poiId: nil,
                levelId: "level-1f",
                eastM: Double(i),
                northM: Double(i),
                upM: 0.0,
                name: "Beta \(i)"
            )
            if case .saved = res {
                // ok
            } else {
                XCTFail("Beta spot #\(i) should save")
            }
        }
        XCTAssertEqual(store.list(stationId: "station-beta").count, maxSpotsPerStation)
        XCTAssertEqual(
            store.saveOrUpdate(
                stationId: "station-beta",
                poiId: nil,
                levelId: "level-1f",
                eastM: 99.0,
                northM: 99.0,
                upM: 0.0,
                name: "Beta 11"
            ),
            .limitReached(limit: maxSpotsPerStation)
        )

        let bytes = persistence.rawData?.count ?? 0
        XCTAssertLessThan(bytes, 10 * 1024, "Serialized My Spots JSON must stay under 10 KB")
    }

    func testEnforcesFortyCharCapRenameAndRemovePersistenceAcrossFileReload() throws {
        let dir = FileManager.default.temporaryDirectory
            .appendingPathComponent("my_spots_test_\(UUID().uuidString)", isDirectory: true)
        defer { try? FileManager.default.removeItem(at: dir) }
        let fileURL = dir.appendingPathComponent("my_spots.json")

        let longJa = "  " + String(repeating: "あ", count: 55) + "  "
        XCTAssertEqual(sanitizeSpotName(longJa).count, maxSpotNameLen)

        let longEmoji = String(repeating: "🌟", count: 45)
        XCTAssertEqual(sanitizeSpotName(longEmoji).count, maxSpotNameLen)

        let store1 = MySpotStore(
            persistence: FileMySpotPersistence(fileURL: fileURL),
            now: { 1000 },
            idGenerator: { "spot-file-1" }
        )
        let saveRes = store1.saveOrUpdate(
            stationId: "station-alpha",
            poiId: "poi-cafe",
            levelId: "level-1f",
            eastM: 10.0,
            northM: 20.0,
            upM: 0.0,
            name: longJa
        )
        if case .saved(let savedSpot) = saveRes {
            XCTAssertEqual(savedSpot.name.count, maxSpotNameLen)
        } else {
            XCTFail("Expected .saved")
        }

        let renamed = try XCTUnwrap(store1.rename(id: "spot-file-1", newName: "  " + String(repeating: "Meeting Spot ", count: 5)))
        XCTAssertEqual(renamed.name.count, maxSpotNameLen)

        // Reload from disk into a brand-new MySpotStore instance.
        let store2 = MySpotStore(persistence: FileMySpotPersistence(fileURL: fileURL))
        let reloaded = try XCTUnwrap(store2.findById("spot-file-1"))
        XCTAssertEqual(reloaded.name, renamed.name)
        XCTAssertEqual(reloaded.poiId, "poi-cafe")

        // Remove and verify persistence across a third reload.
        XCTAssertNotNil(store2.remove(id: "spot-file-1"))
        let store3 = MySpotStore(persistence: FileMySpotPersistence(fileURL: fileURL))
        XCTAssertTrue(store3.list(stationId: "station-alpha").isEmpty)
    }

    func testStalePoiIdSurvivesPackageReloadAndRoutesAsOriginAndDestination() throws {
        let persistence = InMemoryMySpotPersistence()
        let store = MySpotStore(
            persistence: persistence,
            now: { 2000 },
            idGenerator: { "spot-stale" }
        )
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let infoV1 = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let poisV1 = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: infoV1, pois: poisV1, lang: .en)

        let cafe = try XCTUnwrap(poisV1.first { $0.poiId == "poi-cafe" })
        let saveRes = controller.toggleSavePoi(cafe)
        if case .saved = saveRes {
            // ok
        } else {
            XCTFail("Expected .saved")
        }
        controller.renameMySpot(id: "spot-stale", newName: "Favourite Cafe")

        // Package refresh: poi-cafe disappears AND level-1f is replaced by level-1f-v2 at z_m = 0.0.
        let infoV2JSON = """
        {"station_id":"synthetic","name":{"ja":"テスト駅","en":"Test Station"},"generation":2,"schema_version":"1.2",
         "levels":[{"level_id":"level-b1f-v2","floor":0,"name":{"ja":"B1F","en":"B1F"},"short_name":"B1F","ordinal":-1,"z_m":-6.0},
                   {"level_id":"level-1f-v2","floor":1,"name":{"ja":"1F","en":"1F"},"short_name":"1F","ordinal":0,"z_m":0.0}],
         "floors":[{"canonical_level_id":"level-b1f-v2","level_ids":["level-b1f-v2"],"short_name":"B1F","z_m":-6.0},
                   {"canonical_level_id":"level-1f-v2","level_ids":["level-1f-v2"],"short_name":"1F","z_m":0.0}]}
        """
        let poisV2JSON = """
        [{"poi_id":"poi-exit","name":{"ja":"南口","en":"South Exit"},"category":"exit","level_id":"level-1f-v2","node_id":1,"xyz":[0.0,0.0,0.0]}]
        """
        let infoV2 = try KnzJSON.decode(PackageInfo.self, infoV2JSON)
        let poisV2 = try KnzJSON.decode([Poi].self, poisV2JSON)
        controller.load(info: infoV2, pois: poisV2, lang: .en)

        // Spot survived reload and degraded cleanly to a coordinate point on level-1f-v2.
        XCTAssertEqual(controller.state.mySpots.count, 1)
        let resolved = try XCTUnwrap(controller.state.mySpots.first)
        XCTAssertNil(resolved.poi)
        XCTAssertTrue(resolved.isStalePoiFallback)
        XCTAssertEqual(resolved.spot.name, "Favourite Cafe")
        XCTAssertEqual(resolved.resolvedLevelId, "level-1f-v2")
        XCTAssertEqual(resolved.eastM, 40.0, accuracy: 1e-6)
        XCTAssertEqual(resolved.northM, 30.0, accuracy: 1e-6)

        // Tapping opens .designated with saved name and coordinates (no crash!).
        controller.openSavedSpot(id: "spot-stale")
        if case .designated(let point) = controller.state.phase {
            XCTAssertEqual(point.label, "Favourite Cafe")
            XCTAssertEqual(point.levelId, "level-1f-v2")
        } else {
            XCTFail("Expected .designated phase for stale-POI fallback spot")
        }

        // Routable as DESTINATION using coordinates (x, y, level_id).
        controller.routeToSavedSpot(id: "spot-stale")
        let destPlan = try XCTUnwrap(session.last("route.plan"))
        let toObj = try XCTUnwrap(destPlan.object("to"))
        XCTAssertEqual(toObj.double("x") ?? -1, 40.0, accuracy: 1e-6)
        XCTAssertEqual(toObj.double("y") ?? -1, 30.0, accuracy: 1e-6)
        XCTAssertEqual(toObj.string("level_id"), "level-1f-v2")

        // Routable as ORIGIN using coordinates (x, y, level_id).
        controller.startFromSavedSpot(id: "spot-stale")
        controller.selectPoi("poi-exit")
        let originPlan = try XCTUnwrap(session.last("route.plan"))
        let fromObj = try XCTUnwrap(originPlan.object("from"))
        XCTAssertEqual(fromObj.double("x") ?? -1, 40.0, accuracy: 1e-6)
        XCTAssertEqual(fromObj.double("y") ?? -1, 30.0, accuracy: 1e-6)
        XCTAssertEqual(fromObj.string("level_id"), "level-1f-v2")
    }

    func testEmitsStarMarkersViaSetMarkersWithoutClobberingCategoryResultPins() throws {
        let persistence = InMemoryMySpotPersistence()
        let store = MySpotStore(
            persistence: persistence,
            now: { 3000 },
            idGenerator: { "spot-star-1" }
        )
        let session = FakeSession()
        session.searchHitsJSON = #"{"hits":[{"poi_id":"poi-cafe","name":{"ja":"カフェ","en":"Cafe"},"category":"cafe","level_id":"level-1f","node_id":3,"xyz":[40.0,30.0,0.0]}]}"#
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.toggleSavePoi(cafe)

        // Open a category so result pins are pushed via map.set_result_set.
        controller.openCategory(CategoryChip(id: "cafe", label: L10n("カフェ", "Cafe"), iconId: "poi_default_shop", count: 1, isQuick: true))

        let lastResultSet = try XCTUnwrap(map.last("map.set_result_set"))
        let resultIds = (lastResultSet["poi_ids"] as? [String]) ?? []
        XCTAssertEqual(resultIds, ["poi-cafe"])

        let lastMarkers = try XCTUnwrap(map.last("map.set_markers"))
        let markers = try XCTUnwrap(lastMarkers["markers"] as? [[String: Any]])
        XCTAssertEqual(markers.count, 1)
        let star = try XCTUnwrap(markers.first)
        XCTAssertEqual((star["id"] as? NSNumber)?.intValue, StationController.markerSavedSpotBase)
        XCTAssertEqual(star.string("class"), "saved_spot")
        XCTAssertEqual(star.string("level_id"), "level-1f")
        XCTAssertEqual(star.double("east_m") ?? -1, 40.0, accuracy: 1e-6)
        XCTAssertEqual(star.double("north_m") ?? -1, 30.0, accuracy: 1e-6)

        // Tapping the star marker opens the saved spot cleanly.
        controller.onMarkerTap(StationController.markerSavedSpotBase)
        if case .detail(let poi) = controller.state.phase {
            XCTAssertEqual(poi.poiId, "poi-cafe")
        } else {
            XCTFail("Expected .detail phase after tapping star marker")
        }
    }

    private final class MockSensors: SensorCollecting {
        weak var delegate: SensorCollectorDelegate?
        private(set) var isActive = false
        func start() { isActive = true }
        func stop() { isActive = false }
    }

    private final class MockRecorder: TripRecording {
        private(set) var isRecording = false
        func start(stationId: String, packageGeneration: Int) { isRecording = true }
        func stop() -> URL? {
            isRecording = false
            return nil
        }
        func recordSensors(_ payload: [String: Any]) {}
        func recordPin(levelId: String, timestamp: Int64) {}
        func recordConfirmFloor(levelId: String, timestamp: Int64) {}
    }

    func testOpenMySpotsDuringNavigatingEndsNavTearsDownSensorsAndClearsRoute() throws {
        let suiteName = "MySpotStoreTests.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suiteName))
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let sensors = MockSensors()
        let recorder = MockRecorder()
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(
            session: session,
            defaults: defaults,
            sensorCollector: sensors,
            tripRecorder: recorder
        )
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)
        controller.setLiveSensorsEnabled(true)
        controller.setTripRecordingEnabled(true)
        // Live mode drops the demo start point: the traveller pins where they are.
        map.pickJSON = #"{"hit":{"floor":1,"level_id":"level-1f","unit_id":null,"poi_id":null,"enu":[12.0,5.0,0.0]}}"#
        controller.armTeleport()
        controller.onMapTap(x: 10, y: 20)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertNotNil(controller.state.phase.navigation)
        XCTAssertTrue(sensors.isActive)
        XCTAssertTrue(recorder.isRecording)

        controller.openMySpots()

        XCTAssertEqual(controller.state.phase, .mySpots)
        XCTAssertEqual(session.count("nav.end"), 1)
        XCTAssertEqual(session.count("route.clear"), 1)
        XCTAssertFalse(sensors.isActive)
        XCTAssertFalse(recorder.isRecording)
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "plan_2d")
    }

    func testStarPinTapDuringNavigatingIsIgnoredUnlessTeleportArmed() throws {
        var seq = 0
        let store = MySpotStore(
            persistence: InMemoryMySpotPersistence(),
            now: { 4000 + Int64(seq) },
            idGenerator: {
                seq += 1
                return "spot-\(seq)"
            }
        )
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.toggleSavePoint(PickedPoint(x: 12.0, y: 18.0, levelId: "level-b1f", floorShortName: "B1F", label: "Locker Corner"))
        let coordMarkerId = try XCTUnwrap(controller.state.markers.first { $0.kind == .savedSpot }?.id)

        controller.directions(to: cafe)
        controller.startNav()
        XCTAssertNotNil(controller.state.phase.navigation)
        let pinsBefore = session.count("position.pin")

        // Accidental star tap during Navigating (teleportArmed == false) is ignored.
        controller.onMarkerTap(coordMarkerId)
        XCTAssertNotNil(controller.state.phase.navigation)
        XCTAssertEqual(session.count("nav.end"), 0)
        XCTAssertEqual(session.count("route.clear"), 0)
        XCTAssertEqual(session.count("position.pin"), pinsBefore)

        // Fix Sheet teleport armed during Navigating pins at the star's coordinates, disarms, and keeps Navigating.
        controller.startMapTeleportFromFixSheet()
        XCTAssertTrue(controller.state.teleportArmed)
        controller.onMarkerTap(coordMarkerId)

        XCTAssertNotNil(controller.state.phase.navigation)
        XCTAssertFalse(controller.state.teleportArmed)
        XCTAssertEqual(session.count("position.pin"), pinsBefore + 1)
        let pinAt = try XCTUnwrap(session.last("position.pin")?.object("at"))
        XCTAssertEqual(pinAt.double("x") ?? -1, 12.0, accuracy: 1e-6)
        XCTAssertEqual(pinAt.double("y") ?? -1, 18.0, accuracy: 1e-6)
        XCTAssertEqual(pinAt.string("level_id"), "level-b1f")
        XCTAssertEqual(controller.state.toast?.text, Str.teleportedToast)
    }

    func testStarPinTapDuringPreviewClearsRouteBeforeOpeningDetailOrDesignated() throws {
        var seq = 0
        let store = MySpotStore(
            persistence: InMemoryMySpotPersistence(),
            now: { 5000 + Int64(seq) },
            idGenerator: {
                seq += 1
                return "spot-\(seq)"
            }
        )
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.toggleSavePoi(cafe)
        controller.toggleSavePoint(PickedPoint(x: 12.0, y: 18.0, levelId: "level-b1f", floorShortName: "B1F", label: "Bench"))
        let poiMarkerId = try XCTUnwrap(controller.state.markers.first { $0.spotId == "spot-1" }?.id)
        let coordMarkerId = try XCTUnwrap(controller.state.markers.first { $0.spotId == "spot-2" }?.id)

        // Tapping a coordinate star during Preview clears the preview route and focuses level by level_id (N3).
        controller.directions(to: cafe)
        XCTAssertNotNil(controller.state.phase.preview)
        controller.onMarkerTap(coordMarkerId)

        XCTAssertEqual(session.count("route.clear"), 1)
        XCTAssertEqual(map.last("map.set_mode")?.string("mode"), "plan_2d")
        if case .designated(let point) = controller.state.phase {
            XCTAssertEqual(point.levelId, "level-b1f")
        } else {
            XCTFail("Expected .designated phase after tapping coordinate star in Preview")
        }
        let lastFloorCall = try XCTUnwrap(map.last("map.set_floor"))
        XCTAssertEqual(lastFloorCall.string("level_id"), "level-b1f")
        XCTAssertNil(lastFloorCall["floor"])

        // Tapping a live POI star during Preview also clears the preview route before opening Detail.
        controller.directions(to: cafe)
        XCTAssertNotNil(controller.state.phase.preview)
        controller.onMarkerTap(poiMarkerId)

        XCTAssertEqual(session.count("route.clear"), 2)
        if case .detail(let poi) = controller.state.phase {
            XCTAssertEqual(poi.poiId, "poi-cafe")
        } else {
            XCTFail("Expected .detail phase after tapping POI star in Preview")
        }
    }

    func testStarPinTapDuringPickOnMapAppliesEndpointWithoutDestroyingPreviewFlow() throws {
        var seq = 0
        let store = MySpotStore(
            persistence: InMemoryMySpotPersistence(),
            now: { 6000 + Int64(seq) },
            idGenerator: {
                seq += 1
                return "spot-\(seq)"
            }
        )
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.toggleSavePoint(PickedPoint(x: 12.0, y: 18.0, levelId: "level-b1f", floorShortName: "B1F", label: "Meeting Bench"))
        let coordMarkerId = try XCTUnwrap(controller.state.markers.first { $0.kind == .savedSpot }?.id)

        controller.directions(to: cafe)
        controller.editEndpoint(.origin)
        controller.beginMapPick()
        XCTAssertNotNil(controller.state.phase.mapPick)

        controller.onMarkerTap(coordMarkerId)

        let preview = try XCTUnwrap(controller.state.phase.preview, "Star tap in PickOnMap should apply endpoint and return to Preview")
        if case .picked(let originPoint) = preview.origin {
            XCTAssertEqual(originPoint.x, 12.0, accuracy: 1e-6)
            XCTAssertEqual(originPoint.y, 18.0, accuracy: 1e-6)
            XCTAssertEqual(originPoint.levelId, "level-b1f")
        } else {
            XCTFail("Expected .picked origin endpoint")
        }
        XCTAssertEqual(preview.destination, .place(cafe))
        let planFrom = try XCTUnwrap(session.last("route.plan")?.object("from"))
        XCTAssertEqual(planFrom.double("x") ?? -1, 12.0, accuracy: 1e-6)
        XCTAssertEqual(planFrom.double("y") ?? -1, 18.0, accuracy: 1e-6)
        XCTAssertEqual(planFrom.string("level_id"), "level-b1f")
    }

    func testStarPinTapWhileTeleportArmedPinsPositionAndKeepsActivePhase() throws {
        var seq = 0
        let store = MySpotStore(
            persistence: InMemoryMySpotPersistence(),
            now: { 7000 + Int64(seq) },
            idGenerator: {
                seq += 1
                return "spot-\(seq)"
            }
        )
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.toggleSavePoi(cafe)
        controller.toggleSavePoint(PickedPoint(x: 12.0, y: 18.0, levelId: "level-b1f", floorShortName: "B1F", label: "Stairs Landing"))
        let poiMarkerId = try XCTUnwrap(controller.state.markers.first { $0.spotId == "spot-1" }?.id)
        let coordMarkerId = try XCTUnwrap(controller.state.markers.first { $0.spotId == "spot-2" }?.id)

        // Coordinate-only star tap while teleportArmed in Browse pins coordinates and stays in Browse.
        controller.armTeleport(true)
        controller.onMarkerTap(coordMarkerId)
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertFalse(controller.state.teleportArmed)
        let coordPin = try XCTUnwrap(session.last("position.pin")?.object("at"))
        XCTAssertEqual(coordPin.double("x") ?? -1, 12.0, accuracy: 1e-6)
        XCTAssertEqual(coordPin.double("y") ?? -1, 18.0, accuracy: 1e-6)
        XCTAssertEqual(coordPin.string("level_id"), "level-b1f")

        // Live POI star tap while teleportArmed in Browse pins poi_id and stays in Browse.
        controller.armTeleport(true)
        controller.onMarkerTap(poiMarkerId)
        XCTAssertEqual(controller.state.phase, .browse)
        XCTAssertFalse(controller.state.teleportArmed)
        let poiPin = try XCTUnwrap(session.last("position.pin")?.object("at"))
        XCTAssertEqual(poiPin.string("poi_id"), "poi-cafe")
    }

    func testBackFromDetailAndDesignatedOpenedFromMySpotsReturnsToMySpots() throws {
        var seq = 0
        let store = MySpotStore(
            persistence: InMemoryMySpotPersistence(),
            now: { 8000 + Int64(seq) },
            idGenerator: {
                seq += 1
                return "spot-\(seq)"
            }
        )
        let session = FakeSession()
        let map = FakeMap()
        let controller = StationController(session: session, mySpotsStore: store)
        controller.map = map

        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .en)

        let cafe = try XCTUnwrap(pois.first { $0.poiId == "poi-cafe" })
        controller.toggleSavePoi(cafe)
        controller.toggleSavePoint(PickedPoint(x: 12.0, y: 18.0, levelId: "level-b1f", floorShortName: "B1F", label: "Bench"))

        controller.openMySpots()
        XCTAssertEqual(controller.state.phase, .mySpots)

        // POI spot opened from MySpots -> back returns to MySpots.
        controller.openSavedSpot(id: "spot-1")
        if case .detail = controller.state.phase {
            // ok
        } else {
            XCTFail("Expected .detail phase")
        }
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .mySpots)

        // Coordinate spot opened from MySpots -> back returns to MySpots.
        controller.openSavedSpot(id: "spot-2")
        if case .designated = controller.state.phase {
            // ok
        } else {
            XCTFail("Expected .designated phase")
        }
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .mySpots)

        // Back from MySpots returns to Browse.
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .browse)

        // Opened from Browse -> back returns to Browse (not MySpots).
        controller.openSavedSpot(id: "spot-1")
        if case .detail = controller.state.phase {
            // ok
        } else {
            XCTFail("Expected .detail phase")
        }
        XCTAssertTrue(controller.back())
        XCTAssertEqual(controller.state.phase, .browse)
    }
}
