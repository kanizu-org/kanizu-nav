import XCTest
@testable import StaNavi

/// Drives the real libknz_ffi through the Swift wrapper in the simulator: open
/// the bundled synthetic fixture, plan both profiles, walk the route, and draw
/// frames into a map that has no surface (they are skipped, not failed).
final class NativeSmokeTests: XCTestCase {
    private func fixture() throws -> URL {
        let host = Bundle.main
        let url = try XCTUnwrap(host.url(forResource: "sample-interchange", withExtension: "knznav", subdirectory: "fixtures"), "the app bundles the synthetic fixture")
        return url
    }

    func testOpensTheFixturePlansRoutesAndRendersWithoutASurface() throws {
        XCTAssertEqual(Knz.abiVersion, 2)
        let package = try Knz.Package(path: try fixture().path)
        defer { package.close() }
        let info = try KnzJSON.decode(PackageInfo.self, package.describe("info"))
        XCTAssertEqual(info.floors.count, 4)

        let session = try Knz.Session(package)
        defer { session.close() }
        func plan(_ profile: String) throws -> RoutePlan {
            let payload = #"{"from":{"poi_id":"poi-entrance-sw"},"to":{"poi_id":"poi-platform-3"},"profile":"\#(profile)","now_unix_ms":1800000000000}"#
            return try KnzJSON.decode(RoutePlan.self, session.call("route.plan", payload))
        }
        let stepFree = try plan("step_free")
        XCTAssertTrue(stepFree.isRoute)
        XCTAssertTrue(stepFree.stepFree, "a step-free answer has no steps")
        let shortest = try plan("shortest")
        XCTAssertTrue(shortest.isRoute)
        XCTAssertLessThanOrEqual(shortest.distanceM, stepFree.distanceM + 1e-6)
        XCTAssertFalse(try XCTUnwrap(shortest.guidance).steps.isEmpty)

        let walked = try KnzJSON.decode(PositionResult.self, session.call("position.scrub", #"{"progress_m":40,"timestamp_ms":1}"#))
        XCTAssertEqual(try XCTUnwrap(walked.routeProgress).progressM, 40, accuracy: 0.5)

        let map = try Knz.Map(package: package, session: session)
        defer { map.close() }
        let catalog = try KnzJSON.decode(LabelCatalog.self, map.call("map.labels_catalog", ""))
        XCTAssertGreaterThan(catalog.labels.count, 20)
        _ = try map.call("map.fly_to", #"{"east":0,"north":0,"span_m":120}"#)
        let frame = try map.renderFrame(dt: 1.0 / 60, labels: Knz.LabelBuffer(capacity: 64))
        XCTAssertEqual(frame.surfaceStatus, .skipped)
        XCTAssertNotNil(frame.position, "the walked position is projected")
        XCTAssertEqual(frame.packageGeneration, UInt64(info.generation))
        XCTAssertLessThanOrEqual(frame.labels.count, 64)

        _ = try session.call("route.clear", "")
        XCTAssertThrowsError(try session.call("position.scrub", #"{"progress_m":1,"timestamp_ms":2}"#)) { error in
            XCTAssertEqual((error as? KnzError)?.code, "no_active_route")
        }
    }

    func testErrorsCrossTheABIAsTypedErrorsAndClosedHandlesRefuse() throws {
        XCTAssertThrowsError(try Knz.Package(path: NSTemporaryDirectory() + "missing.knznav")) { error in
            XCTAssertEqual((error as? KnzError)?.status, KnzError.errorStatus)
        }
        let package = try Knz.Package(path: try fixture().path)
        let session = try Knz.Session(package)
        XCTAssertThrowsError(try session.call("route.teleport", "{}")) { error in
            XCTAssertEqual((error as? KnzError)?.code, "unknown_method")
        }
        session.close()
        session.close() // closing twice is a no-op
        XCTAssertThrowsError(try session.call("session.fence", "")) { error in
            XCTAssertEqual((error as? KnzError)?.code, "closed")
        }
        package.close()
    }

    func testFixturesAreInstalledAtomicallyWithFileProtection() throws {
        let installed = try Packages.installBundled(from: .main)
        XCTAssertFalse(installed.isEmpty)
        for url in installed {
            let attributes = try FileManager.default.attributesOfItem(atPath: url.path)
            // The simulator has no data protection and may not report a class at all; a device must report this one.
            if let protection = attributes[.protectionKey] as? FileProtectionType {
                XCTAssertEqual(protection, Packages.protection, url.lastPathComponent)
            }
        }
        // A second install with an unchanged stamp leaves the files alone (an open mapping keeps its inode either way).
        let before = try FileManager.default.attributesOfItem(atPath: installed[0].path)[.systemFileNumber] as? Int
        _ = try Packages.installBundled(from: .main)
        let after = try FileManager.default.attributesOfItem(atPath: installed[0].path)[.systemFileNumber] as? Int
        XCTAssertEqual(before, after)
        // No temporary file is left behind.
        let leftovers = try FileManager.default.contentsOfDirectory(atPath: installed[0].deletingLastPathComponent().path).filter { $0.hasSuffix(".tmp") }
        XCTAssertEqual(leftovers, [])
    }

    func testAPackageFromDocumentsIsOpenedFromAPrivateCopy() throws {
        let fm = FileManager.default
        let source = fm.temporaryDirectory.appendingPathComponent("copy-test-\(UUID().uuidString).knznav")
        try Data("first".utf8).write(to: source)
        defer { try? fm.removeItem(at: source) }

        let copy = try Packages.openableCopy(of: source)
        defer { try? fm.removeItem(at: copy.deletingLastPathComponent()) }
        XCTAssertNotEqual(copy.path, source.path)
        XCTAssertEqual(try Data(contentsOf: copy), Data("first".utf8))
        // Unchanged: the same copy, not a new one.
        XCTAssertEqual(try Packages.openableCopy(of: source), copy)

        // Overwritten (as Finder or Files would): a new copy, and the old one goes.
        try Data("second, longer".utf8).write(to: source)
        let next = try Packages.openableCopy(of: source)
        XCTAssertNotEqual(next, copy)
        XCTAssertEqual(try Data(contentsOf: next), Data("second, longer".utf8))
        XCTAssertFalse(fm.fileExists(atPath: copy.path))
    }
}
