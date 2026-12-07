import XCTest
@testable import StaNavi

/// The same cases as `apps/web/scripts/check-routing.ts` check 11 and the Android
/// `FloorRailModelTest`, so the three shells agree.
final class FloorRailModelTests: XCTestCase {
    // A 12-storey tower, top-down: 30F 29F 28F 7F 6F 5F 4F 3F 2F 1F B1 B2 (floor index = position from the bottom).
    private let ordinals = [30, 29, 28, 7, 6, 5, 4, 3, 2, 1, -1, -2]
    private var tower: [RailFloor] { ordinals.enumerated().map { RailFloor(index: ordinals.count - 1 - $0.offset, ordinal: $0.element) } }
    private func index(_ ordinal: Int) -> Int { tower.first { $0.ordinal == ordinal }!.index }

    func testSevenStoreysOrFewerShowEveryFloor() {
        XCTAssertEqual(FloorRailModel.railWindow(count: 7, activePosition: 3), RailWindow(start: 0, end: 7, compact: false))
        XCTAssertEqual(FloorRailModel.offsetRange(count: 7, activePosition: 3), 0...0)
        let entries = FloorRailModel.railEntries(Array(tower.prefix(7)), window: FloorRailModel.railWindow(count: 7, activePosition: 0))
        XCTAssertFalse(entries.contains { if case .gap = $0 { return true } else { return false } })
    }

    func testATallStationShowsFiveWholePillsAroundTheActiveFloor() {
        XCTAssertEqual(FloorRailModel.railWindow(count: 12, activePosition: 0), RailWindow(start: 0, end: 5, compact: true))
        XCTAssertEqual(FloorRailModel.railWindow(count: 12, activePosition: 11), RailWindow(start: 7, end: 12, compact: true))
        XCTAssertEqual(FloorRailModel.railWindow(count: 12, activePosition: 4), RailWindow(start: 2, end: 7, compact: true))
        let range = FloorRailModel.offsetRange(count: 12, activePosition: 4)
        XCTAssertEqual(FloorRailModel.railWindow(count: 12, activePosition: 4, offset: range.lowerBound), RailWindow(start: 0, end: 5, compact: true))
        XCTAssertEqual(FloorRailModel.railWindow(count: 12, activePosition: 4, offset: range.upperBound), RailWindow(start: 7, end: 12, compact: true))
    }

    func testSkippedStoreysGetOneDividerAndTheSteppersCarryWhatIsPastThem() {
        let window = FloorRailModel.railWindow(count: 12, activePosition: 4)
        let entries = FloorRailModel.railEntries(tower, window: window)
        XCTAssertEqual(entries.filter { if case .gap = $0 { return true } else { return false } }, [.gap(above: 2, below: 3)])
        XCTAssertEqual(entries.filter { if case .floor = $0 { return true } else { return false } }.count, 5)
        let route: Set<Int> = [index(30), index(-2)]
        let counts = [index(29): 2, index(1): 3, index(-1): 1]
        let past = FloorRailModel.offWindow(tower, window: window, routeFloors: route, counts: counts)
        XCTAssertEqual(past.above, OffWindow(route: true, count: 2, floors: 2))
        XCTAssertEqual(past.below, OffWindow(route: true, count: 4, floors: 5))
    }

    func testAllFloorsStacksAtMostFiveStoreysAndTallStacksSpreadLess() {
        XCTAssertEqual(FloorRailModel.stackedFloors(tower, activeIndex: index(5)), Set([5, 4, 3, 2, 1].map(index)))
        XCTAssertEqual(FloorRailModel.stackStoreys(tower, activeIndex: index(5)), 5)
        XCTAssertEqual(FloorRailModel.stackStoreys(tower, activeIndex: index(-2)), 1)
        XCTAssertEqual(FloorRailModel.explodeMax(1), 2.2, accuracy: 1e-9)
        XCTAssertEqual(FloorRailModel.explodeMax(5), 1.15, accuracy: 1e-9)
        XCTAssertEqual(FloorRailModel.explodeMax(9), 1.15, accuracy: 1e-9)
        XCTAssertEqual(FloorRailModel.effectiveExplode(2, mode: .singleFloor, storeys: 2), 1)
        XCTAssertEqual(FloorRailModel.effectiveExplode(2, mode: .stack, storeys: 5), 1.15, accuracy: 1e-9)
        XCTAssertEqual(FloorRailModel.effectiveExplode(1.4, mode: .stack, storeys: 2), 1.4, accuracy: 1e-9)
        XCTAssertEqual(FloorRailModel.floorGroups(tower).map(\.key), [.above, .below])
        XCTAssertEqual(FloorRailModel.floorGroups(tower).map(\.floors.count), [10, 2])
    }

    func testRailFloorsComeTopDownWithTheirLevelOrdinals() throws {
        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        XCTAssertEqual(FloorRailModel.railFloors(info), [RailFloor(index: 1, ordinal: 0), RailFloor(index: 0, ordinal: -1)])
    }

    func testTheControllerSendsCutawayModeAndKeepsTheRequestedSpread() throws {
        let map = FakeMap()
        let controller = StationController(session: FakeSession(), requestRender: {}, now: { 1_000 })
        controller.map = map
        let info = try KnzJSON.decode(PackageInfo.self, packageInfoJSON)
        let pois = try KnzJSON.decode([Poi].self, poisJSON)
        controller.load(info: info, pois: pois, lang: .ja)
        XCTAssertEqual(controller.state.cutawayMode, .singleFloor)
        XCTAssertEqual(map.count("map.set_cutaway_mode"), 0, "a new map already opens on a single floor")
        controller.setCutawayMode(.stack)
        XCTAssertEqual(map.last("map.set_cutaway_mode")?.string("mode"), "stack")
        controller.setCutawayMode(.stack)
        XCTAssertEqual(map.count("map.set_cutaway_mode"), 1, "the same mode twice is one call")
        controller.setExplode(3)
        XCTAssertEqual(try XCTUnwrap(map.last("map.set_explode")?.double("factor")), 2.2, accuracy: 1e-9)
        XCTAssertEqual(controller.state.explode, 2.2, accuracy: 1e-9)
        // A reload (a new map) carries the user's choice over.
        controller.load(info: info, pois: pois, lang: .ja)
        XCTAssertEqual(controller.state.cutawayMode, .stack)
        XCTAssertEqual(map.count("map.set_cutaway_mode"), 2)
        XCTAssertEqual(map.count("map.set_explode"), 2)
    }
}
