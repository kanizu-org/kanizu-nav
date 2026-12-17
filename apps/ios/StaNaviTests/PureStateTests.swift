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

final class NavStateDecodingTests: XCTestCase {
    func testDecodesBannerAnchorJaLookaheadAndTransitionWrongStop() throws {
        let json = """
        {
          "seq": 12,
          "fence": {"package_generation": 2, "overlay_revision": 3},
          "mode": "live",
          "phase": {"kind": "transition", "transition": 0, "stage": "wrong_stop"},
          "confidence": "medium",
          "banner": {
            "glyph": "elevator_down",
            "chained": "turn_right",
            "countdown_m": 15,
            "approximate": true,
            "primary": {"text": "Take Elevator A down to B1", "lang": "en"},
            "lookahead": {"glyph": "turn_right", "text": {"text": "Then turn right at Central Gate", "lang": "en"}},
            "tone": "attention",
            "anchors": ["Elevator A", "B1"],
            "anchor_ja": "エレベーターA · B1"
          },
          "hud": {
            "remaining_m": 85.5,
            "remaining_s": 72.0,
            "progress": 0.4,
            "floor_changes_left": 1,
            "strip": [
              {"level_id": "level-2f", "short_name": "2F", "share": 0.4, "connector": "elevator"},
              {"level_id": "level-b1f", "short_name": "B1", "share": 0.6}
            ],
            "strip_at": 0.45
          },
          "transition": {
            "transition_index": 0,
            "asset_id": "elev-a",
            "kind": "elevator",
            "direction": "down",
            "from": {"level_id": "level-2f", "short_name": "2F"},
            "to": {"level_id": "level-b1f", "short_name": "B1"},
            "stage": "wrong_stop",
            "ride_fraction": 0.5,
            "flight_count": 2,
            "observed_stop": {"level_id": "level-1f", "short_name": "1F"},
            "door": {"entry": "front", "exit": "rear"},
            "stops": ["2F", "1F", "B1"]
          },
          "prompt": {
            "kind": "reroute_offer",
            "delta_s": -30.0,
            "delta_m": -25.0,
            "new_duration_s": 42.0,
            "new_distance_m": 60.5,
            "fare_gate_change": true
          },
          "cues": [
            {
              "cue_seq": 5,
              "kind": "transition_stage",
              "step_index": 2,
              "haptic": "warning",
              "spoken": {"text": "This is 1F, stay on for B1", "lang": "en"},
              "voice_level": "alerts",
              "timestamp_ms": 12345
            }
          ],
          "step_index": 2,
          "step_count": 5,
          "progress_m": 42.0,
          "locale": "en",
          "voice": "alerts"
        }
        """
        let nav = try KnzJSON.decode(NavState.self, json)
        XCTAssertEqual(nav.seq, 12)
        XCTAssertTrue(nav.phase.isTransition)
        XCTAssertEqual(nav.phase.stage, "wrong_stop")
        XCTAssertEqual(nav.banner.glyph, "elevator_down")
        XCTAssertEqual(nav.banner.chained, "turn_right")
        XCTAssertEqual(nav.banner.countdownM, 15)
        XCTAssertTrue(nav.banner.approximate)
        XCTAssertEqual(nav.banner.anchorJa, "エレベーターA · B1")
        XCTAssertEqual(nav.banner.lookahead?.glyph, "turn_right")
        XCTAssertEqual(nav.hud.strip.map(\.shortName), ["2F", "B1"])
        XCTAssertEqual(nav.transition?.observedStop?.shortName, "1F")
        XCTAssertEqual(nav.transition?.door?.exit, "rear")
        XCTAssertEqual(nav.transition?.stops, ["2F", "1F", "B1"])
        XCTAssertEqual(nav.prompt?.kind, "reroute_offer")
        XCTAssertEqual(nav.prompt?.fareGateChange, true)
        XCTAssertEqual(nav.cues.first?.cueSeq, 5)
    }

    func testDecodesAllPromptKindsAndArrival() throws {
        let wrongFloor = try KnzJSON.decode(
            NavPrompt.self,
            #"{"kind":"wrong_floor","observed":{"level_id":"level-b1f","short_name":"B1F"},"expected":{"level_id":"level-1f","short_name":"1F"}}"#
        )
        XCTAssertEqual(wrongFloor.kind, "wrong_floor")
        XCTAssertEqual(wrongFloor.observed?.shortName, "B1F")
        XCTAssertEqual(wrongFloor.expected?.shortName, "1F")

        let waitAlt = try KnzJSON.decode(NavPrompt.self, #"{"kind":"elevator_wait_alternative","waited_s":45}"#)
        XCTAssertEqual(waitAlt.kind, "elevator_wait_alternative")
        XCTAssertEqual(waitAlt.waitedS, 45)

        let blocked = try KnzJSON.decode(NavPrompt.self, #"{"kind":"step_free_blocked"}"#)
        XCTAssertEqual(blocked.kind, "step_free_blocked")

        let arrival = try KnzJSON.decode(
            NavArrival.self,
            #"{"arrived":true,"level":{"level_id":"level-1f","short_name":"1F"},"distance_m":70.0,"floor_changes":1,"side":"right"}"#
        )
        XCTAssertTrue(arrival.arrived)
        XCTAssertEqual(arrival.side, "right")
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
        for stem in ["bus", "information", "locker", "midori_no_madoguchi", "multipurpose_toilet",
                     "smoking", "ticket", "toilet_man", "toilet_woman"] {
            let path = "icon/map_elements/map/facility/map_facility_\(stem).svg"
            XCTAssertEqual(StaNaviIcon.assetName(iconId: path), "stanavi_\(stem)")
            XCTAssertEqual(StaNaviIcon.assetName(iconId: nil, category: stem), "stanavi_\(stem)")
        }
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "marker_toilet_man"), "stanavi_toilet_man")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "map_floor_access_elevator_down"), "stanavi_elevator_down")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "poi_default_toilet"), "stanavi_toilet")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "map_floor_access_elevator"), "stanavi_elevator")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: nil, category: "locker"), "stanavi_locker")
        XCTAssertEqual(StaNaviIcon.assetName(iconId: "unknown_icon", category: nil), "stanavi_other")
    }

    func testAbi5PipFrameFlagsAndPipResponseDecoding() throws {
        let frame = MapFrame(
            pacing: .slow,
            activeFloor: 1,
            viewMode: MapFrame.viewPlan2D,
            surfaceStatus: .presented,
            packageGeneration: 1,
            position: nil,
            labels: [],
            pipFlags: MapFrame.pipFlagActive | MapFrame.pipFlagReady | MapFrame.pipFlagElevator,
            pipTransitionIndex: 2
        )
        XCTAssertTrue(frame.pipActive)
        XCTAssertTrue(frame.pipReady)
        XCTAssertTrue(frame.pipElevator)
        XCTAssertFalse(frame.pipCachedHit)
        XCTAssertEqual(frame.pipTransitionIndex, 2)

        // Rust's exact `map.set_pip` reply shape (crates/knz-ffi/src/map.rs `set_pip`).
        let json = #"{"active":true,"ready":true,"kind":"elevator","transition_index":2,"from_level":"L1","to_level":"L3","stops":[{"level_id":"L1","short_name":"1F","ordinal":0,"is_stop":true,"door_bearing_deg":0.0},{"level_id":"L2","short_name":"2F","ordinal":1,"is_stop":false,"door_bearing_deg":null},{"level_id":"L3","short_name":"3F","ordinal":2,"is_stop":true,"door_bearing_deg":180.0}],"board_door_deg":0.0,"exit_door_deg":180.0}"#
        let response = try KnzJSON.decode(PipResponse.self, json)
        XCTAssertTrue(response.active)
        XCTAssertTrue(response.ready)
        XCTAssertEqual(response.kind, "elevator")
        XCTAssertEqual(response.transitionIndex, 2)
        XCTAssertEqual(response.fromLevel, "L1")
        XCTAssertEqual(response.toLevel, "L3")
        XCTAssertEqual(response.stops.count, 3)
        XCTAssertEqual(response.stops.map { $0.ordinal }, [0, 1, 2])
        XCTAssertEqual(response.stops.map { $0.isStop }, [true, false, true])
        XCTAssertEqual(response.stops[0].doorBearingDeg, 0.0)
        XCTAssertNil(response.stops[1].doorBearingDeg)
        XCTAssertEqual(response.stops[2].doorBearingDeg, 180.0)
        XCTAssertEqual(
            CutawayPipHelpers.resolveCabExitSide(
                doorExit: nil,
                boardDoorDeg: response.boardDoorDeg,
                exitDoorDeg: response.exitDoorDeg
            ),
            "rear"
        )
        XCTAssertEqual(
            CutawayPipHelpers.resolveCabExitSide(doorExit: "left", boardDoorDeg: 0, exitDoorDeg: 180),
            "left"
        )
    }
}
