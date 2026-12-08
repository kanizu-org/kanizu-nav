import XCTest
@testable import StaNavi

final class SideloadStoreTests: XCTestCase {
    private var root: URL!
    private var work: URL!

    override func setUpWithError() throws {
        let base = FileManager.default.temporaryDirectory.appendingPathComponent("SideloadStoreTests-\(UUID().uuidString)", isDirectory: true)
        root = base.appendingPathComponent("store", isDirectory: true)
        work = base.appendingPathComponent("work", isDirectory: true)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: root.deletingLastPathComponent())
    }

    /// Minimal valid uncompressed (STORE) ZIP builder for tests with `manifest.json` + payload.
    private func makeBundle(name: String, manifest: String, payload: String) throws -> URL {
        let url = work.appendingPathComponent(name)
        let data = Self.buildStoreZip(entries: [
            ("manifest.json", Data(manifest.utf8)),
            ("data.bin", Data(payload.utf8)),
        ])
        try data.write(to: url)
        return url
    }

    private static func buildStoreZip(entries: [(String, Data)]) -> Data {
        var out = Data()
        var central = Data()
        for (name, body) in entries {
            let nameData = Data(name.utf8)
            let localOffset = UInt32(out.count)
            // Local file header
            out.append(contentsOf: [0x50, 0x4B, 0x03, 0x04])
            appendLE16(&out, 20) // version needed
            appendLE16(&out, 0)  // flags
            appendLE16(&out, 0)  // method: STORE
            appendLE16(&out, 0)  // mod time
            appendLE16(&out, 0)  // mod date
            appendLE32(&out, 0)  // crc32 (unused by structural validator)
            appendLE32(&out, UInt32(body.count))
            appendLE32(&out, UInt32(body.count))
            appendLE16(&out, UInt16(nameData.count))
            appendLE16(&out, 0)  // extra len
            out.append(nameData)
            out.append(body)

            // Central directory header
            central.append(contentsOf: [0x50, 0x4B, 0x01, 0x02])
            appendLE16(&central, 20)
            appendLE16(&central, 20)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE32(&central, 0)
            appendLE32(&central, UInt32(body.count))
            appendLE32(&central, UInt32(body.count))
            appendLE16(&central, UInt16(nameData.count))
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE16(&central, 0)
            appendLE32(&central, 0)
            appendLE32(&central, localOffset)
            central.append(nameData)
        }
        let cdOffset = UInt32(out.count)
        let cdSize = UInt32(central.count)
        out.append(central)

        // End of central directory
        out.append(contentsOf: [0x50, 0x4B, 0x05, 0x06])
        appendLE16(&out, 0)
        appendLE16(&out, 0)
        appendLE16(&out, UInt16(entries.count))
        appendLE16(&out, UInt16(entries.count))
        appendLE32(&out, cdSize)
        appendLE32(&out, cdOffset)
        appendLE16(&out, 0)
        return out
    }

    private static func appendLE16(_ data: inout Data, _ v: UInt16) {
        data.append(UInt8(v & 0xFF))
        data.append(UInt8((v >> 8) & 0xFF))
    }

    private static func appendLE32(_ data: inout Data, _ v: UInt32) {
        data.append(UInt8(v & 0xFF))
        data.append(UInt8((v >> 8) & 0xFF))
        data.append(UInt8((v >> 16) & 0xFF))
        data.append(UInt8((v >> 24) & 0xFF))
    }

    private final class FakeSession: JSONCaller {
        var calls: [(String, String)] = []
        func call(_ method: String, _ payload: String) throws -> String {
            calls.append((method, payload))
            return #"{"applied":1}"#
        }
    }

    private struct SimulatedCorruptOpenError: Error {}

    func testAtomicContentAddressedInstallNeverOverwritesInPlace() throws {
        let store = SideloadStore(root: root)
        let v1 = try makeBundle(name: "station_v1.knznav", manifest: #"{"station_id":"demo-central","v":1}"#, payload: "p1")
        let v2 = try makeBundle(name: "station_v2.knznav", manifest: #"{"station_id":"demo-central","v":2}"#, payload: "p2")

        let r1 = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "stamp-1")
        XCTAssertFalse(r1.reused)
        XCTAssertEqual(r1.hash.count, 64)
        XCTAssertNil(r1.pointer.previous)
        XCTAssertTrue(FileManager.default.fileExists(atPath: r1.url.path))

        let r1Reused = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "stamp-1")
        XCTAssertTrue(r1Reused.reused)
        XCTAssertEqual(r1Reused.hash, r1.hash)

        let v1DataBefore = try Data(contentsOf: r1.url)
        let r2 = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "stamp-2")
        XCTAssertFalse(r2.reused)
        XCTAssertNotEqual(r1.hash, r2.hash)
        XCTAssertEqual(r2.pointer.previous, r1.hash)
        XCTAssertEqual(r2.pointer.active, r2.hash)
        XCTAssertEqual(try Data(contentsOf: r1.url), v1DataBefore, "previous mmap'd file remains untouched")

        let contents = try FileManager.default.contentsOfDirectory(at: store.stationDir(for: "demo.knznav"), includingPropertiesForKeys: nil)
        XCTAssertTrue(contents.allSatisfy { $0.pathExtension != "tmp" })
    }

    func testValidationFailureRejectsCorruptBundleWithoutChangingPointer() throws {
        let store = SideloadStore(root: root)
        let good = try makeBundle(name: "good.knznav", manifest: #"{"station_id":"demo-central"}"#, payload: "ok")
        let bad = work.appendingPathComponent("corrupt.knznav")
        try Data("not a zip".utf8).write(to: bad)

        let installed = try store.install(stationKey: "demo.knznav", source: good, sourceStamp: "s1")
        XCTAssertThrowsError(try store.install(stationKey: "demo.knznav", source: bad, sourceStamp: "s2"))

        let ptr = store.readPointer(for: "demo.knznav")
        XCTAssertEqual(ptr?.active, installed.hash)
        XCTAssertNil(ptr?.previous)
    }

    func testAutomaticRollbackOnCorruptOpenPersistsHealthyPreviousPointer() throws {
        let store = SideloadStore(root: root)
        let v1 = try makeBundle(name: "rb1.knznav", manifest: #"{"v":1}"#, payload: "ok-1")
        let v2 = try makeBundle(name: "rb2.knznav", manifest: #"{"v":2}"#, payload: "bad-2")

        let r1 = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "s1")
        let r2 = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "s2")
        XCTAssertEqual(r2.pointer.previous, r1.hash)

        let opened = try store.openWithRollback(stationKey: "demo.knznav") { url -> String in
            let hash = url.deletingPathExtension().lastPathComponent
            if hash == r2.hash { throw SimulatedCorruptOpenError() }
            return hash
        }
        XCTAssertTrue(opened.rolledBack)
        XCTAssertEqual(opened.hash, r1.hash)
        XCTAssertEqual(opened.value, r1.hash)

        let ptrAfter = store.readPointer(for: "demo.knznav")
        XCTAssertEqual(ptrAfter?.active, r1.hash)
        XCTAssertNil(ptrAfter?.previous)
        XCTAssertEqual(ptrAfter?.rejectedStamp, "s2")

        // Re-opening the same bad source stamp short-circuits cleanly to healthy v1 with zero re-install.
        var validateCalls = 0
        let skippedBad = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "s2") { url in
            validateCalls += 1
            try SideloadStore.validateZipManifest(at: url)
        }
        XCTAssertTrue(skippedBad.reused)
        XCTAssertEqual(skippedBad.hash, r1.hash)
        XCTAssertEqual(validateCalls, 0)

        let reopened = try store.openWithRollback(stationKey: "demo.knznav") { $0.deletingPathExtension().lastPathComponent }
        XCTAssertFalse(reopened.rolledBack)
        XCTAssertEqual(reopened.hash, r1.hash)

        // A new fixed bundle with a new source stamp installs normally and clears rejectedStamp.
        let v3 = try makeBundle(name: "rb3.knznav", manifest: #"{"v":3}"#, payload: "fixed-3")
        let r3 = try store.install(stationKey: "demo.knznav", source: v3, sourceStamp: "s3")
        XCTAssertFalse(r3.reused)
        XCTAssertEqual(r3.pointer.active, r3.hash)
        XCTAssertEqual(r3.pointer.previous, r1.hash)
        XCTAssertNil(r3.pointer.rejectedStamp)
    }

    func testDeferredGcPreservesActivePreviousAndInUseHashes() throws {
        let store = SideloadStore(root: root)
        let v1 = try makeBundle(name: "gc1.knznav", manifest: #"{"v":1}"#, payload: "1")
        let v2 = try makeBundle(name: "gc2.knznav", manifest: #"{"v":2}"#, payload: "2")
        let v3 = try makeBundle(name: "gc3.knznav", manifest: #"{"v":3}"#, payload: "3")

        let r1 = try store.install(stationKey: "demo.knznav", source: v1, sourceStamp: "s1")
        let r2 = try store.install(stationKey: "demo.knznav", source: v2, sourceStamp: "s2")
        let r3 = try store.install(stationKey: "demo.knznav", source: v3, sourceStamp: "s3")

        XCTAssertEqual(store.gc(stationKey: "demo.knznav", inUseHashes: [r1.hash]), 0)
        XCTAssertTrue(FileManager.default.fileExists(atPath: r1.url.path))

        XCTAssertEqual(store.gc(stationKey: "demo.knznav", inUseHashes: [r3.hash]), 1)
        XCTAssertFalse(FileManager.default.fileExists(atPath: r1.url.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: r2.url.path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: r3.url.path))
    }

    func testOfflineOverlayPersistsPerStationIdAndReappliesOnReopen() throws {
        let store = SideloadStore(root: root)
        let overlayA = #"{"station_id":"station-alpha","outages":[{"asset_id":"ev-a"}]}"#
        let overlayB = #"{"station_id":"station-beta","outages":[{"asset_id":"ev-b"}]}"#

        try store.saveOverlay(stationId: "station-alpha", overlayJSON: overlayA)
        try store.saveOverlay(stationId: "station-beta", overlayJSON: overlayB)

        XCTAssertEqual(store.loadOverlay(stationId: "station-alpha"), overlayA)
        XCTAssertEqual(store.loadOverlay(stationId: "station-beta"), overlayB)
        XCTAssertNil(store.loadOverlay(stationId: "station-gamma"))

        let session = FakeSession()
        XCTAssertTrue(store.reapplyOverlay(stationId: "station-alpha", session: session))
        XCTAssertEqual(session.calls.count, 1)
        XCTAssertEqual(session.calls.first?.0, "overlay.apply")
        XCTAssertEqual(session.calls.first?.1, overlayA)
        XCTAssertFalse(store.reapplyOverlay(stationId: "station-gamma", session: session))

        store.clearOverlay(stationId: "station-alpha")
        XCTAssertNil(store.loadOverlay(stationId: "station-alpha"))
        XCTAssertEqual(store.loadOverlay(stationId: "station-beta"), overlayB)
    }

    func testThermalTierScaleCapAndFrameRateRanges() {
        XCTAssertEqual(ThermalTier(processInfoState: .nominal), .nominal)
        XCTAssertEqual(ThermalTier(processInfoState: .fair), .fair)
        XCTAssertEqual(ThermalTier(processInfoState: .serious), .serious)
        XCTAssertEqual(ThermalTier(processInfoState: .critical), .critical)

        // Gem #8: 3x phone capped at 2.0x Nominal, stepping down under thermal load.
        XCTAssertEqual(ThermalTier.nominal.cappedScale(for: 3.0), 2.0, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.fair.cappedScale(for: 3.0), 1.75, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.serious.cappedScale(for: 3.0), 1.5, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.critical.cappedScale(for: 3.0), 1.25, accuracy: 0.001)
        XCTAssertEqual(ThermalTier.nominal.cappedScale(for: 2.0), 2.0, accuracy: 0.001)

        // CADisplayLink pacing (Doc #7 Gem 3.4):
        // - FULL: capped at 60 Hz for Nominal/Fair, 30 Hz for Serious, 15..30 (preferred 20) for Critical.
        // - SLOW: 30 Hz Nominal, 20 Hz Fair, 15 Hz (15..20) Serious/Critical.
        let fullNominal = ThermalTier.nominal.frameRateRange(for: .full)
        XCTAssertEqual(fullNominal.minimum, 30)
        XCTAssertEqual(fullNominal.maximum, 60)
        XCTAssertEqual(fullNominal.preferred, 60)
        let fullFair = ThermalTier.fair.frameRateRange(for: .full)
        XCTAssertEqual(fullFair.minimum, 30)
        XCTAssertEqual(fullFair.maximum, 60)
        XCTAssertEqual(fullFair.preferred, 60)
        let fullSerious = ThermalTier.serious.frameRateRange(for: .full)
        XCTAssertEqual(fullSerious.minimum, 20)
        XCTAssertEqual(fullSerious.maximum, 30)
        XCTAssertEqual(fullSerious.preferred, 30)
        let fullCritical = ThermalTier.critical.frameRateRange(for: .full)
        XCTAssertEqual(fullCritical.minimum, 15)
        XCTAssertEqual(fullCritical.maximum, 30)
        XCTAssertEqual(fullCritical.preferred, 20)
        let slowNominal = ThermalTier.nominal.frameRateRange(for: .slow)
        XCTAssertEqual(slowNominal.minimum, 15)
        XCTAssertEqual(slowNominal.maximum, 30)
        XCTAssertEqual(slowNominal.preferred, 30)
        let slowFair = ThermalTier.fair.frameRateRange(for: .slow)
        XCTAssertEqual(slowFair.minimum, 15)
        XCTAssertEqual(slowFair.maximum, 30)
        XCTAssertEqual(slowFair.preferred, 20)
        let slowSerious = ThermalTier.serious.frameRateRange(for: .slow)
        XCTAssertEqual(slowSerious.minimum, 15)
        XCTAssertEqual(slowSerious.maximum, 20)
        XCTAssertEqual(slowSerious.preferred, 15)
        let slowCritical = ThermalTier.critical.frameRateRange(for: .slow)
        XCTAssertEqual(slowCritical.minimum, 15)
        XCTAssertEqual(slowCritical.maximum, 20)
        XCTAssertEqual(slowCritical.preferred, 15)
    }
}
