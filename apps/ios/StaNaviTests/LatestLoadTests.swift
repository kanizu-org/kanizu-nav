import XCTest
@testable import StaNavi

@MainActor
final class LatestLoadTests: XCTestCase {
    /// Stands in for a package + session + map set.
    private final class Handle: Closeable, @unchecked Sendable {
        let name: String
        private let lock = NSLock()
        private var closes = 0

        init(_ name: String) { self.name = name }

        var closed: Bool { lock.withLock { closes > 0 } }
        var closeCount: Int { lock.withLock { closes } }

        func close() { lock.withLock { closes += 1 } }
    }

    private var installed: [String] = []
    private var failures: [String] = []

    /// A build that blocks its worker thread, like a native open, until `release` is signalled.
    private func blockingBuild(_ handle: Handle, started: DispatchSemaphore, release: DispatchSemaphore) -> @Sendable () throws -> Handle {
        {
            started.signal()
            _ = release.wait(timeout: .now() + 5)
            return handle
        }
    }

    private func start(_ loads: LatestLoad<Handle>, _ build: @escaping @Sendable () throws -> Handle) -> Task<Void, Never> {
        loads.start(build: build, install: { self.installed.append($0.name) }, failed: { self.failures.append("\($0)") })
    }

    /// Waits for a semaphore without blocking the main actor the loads resume on.
    private func wait(_ semaphore: DispatchSemaphore) async -> Bool {
        await withCheckedContinuation { continuation in
            DispatchQueue.global().async { continuation.resume(returning: semaphore.wait(timeout: .now() + 5) == .success) }
        }
    }

    func testANewerPickWinsAndTheSupersededResultIsClosed() async {
        let loads = LatestLoad<Handle>()
        let slow = Handle("slow")
        let started = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let first = start(loads, blockingBuild(slow, started: started, release: release))
        let didStart = await wait(started)
        XCTAssertTrue(didStart)

        let fast = Handle("fast")
        let second = start(loads, { fast })
        await second.value
        release.signal() // the superseded build finishes after the newer one was installed
        await first.value

        XCTAssertEqual(installed, ["fast"])
        XCTAssertEqual(slow.closeCount, 1, "the superseded set is freed, once")
        XCTAssertFalse(fast.closed, "the installed set is the caller's")
        XCTAssertTrue(failures.isEmpty)
    }

    func testALoadCancelledBeforeItFinishesClosesWhatItBuilt() async {
        let loads = LatestLoad<Handle>()
        let orphan = Handle("orphan")
        let started = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let task = start(loads, blockingBuild(orphan, started: started, release: release))
        let didStart = await wait(started)
        XCTAssertTrue(didStart)

        loads.cancel() // the app tears down while the package is still being opened
        release.signal()
        await task.value

        XCTAssertTrue(installed.isEmpty)
        XCTAssertEqual(orphan.closeCount, 1, "the cancelled set is freed")
    }

    func testAFailedBuildReportsAndInstallsNothing() async {
        let loads = LatestLoad<Handle>()
        await start(loads, { throw KnzError(code: "corrupt_package", message: "bad crc") }).value
        XCTAssertTrue(installed.isEmpty)
        XCTAssertEqual(failures.count, 1)
        XCTAssertTrue(failures.first?.contains("corrupt_package") == true)
    }

    func testAFailureOfASupersededLoadIsNotReported() async {
        let loads = LatestLoad<Handle>()
        let started = DispatchSemaphore(value: 0)
        let release = DispatchSemaphore(value: 0)
        let first = start(loads, {
            started.signal()
            _ = release.wait(timeout: .now() + 5)
            throw KnzError(code: "corrupt_package", message: "bad crc")
        })
        let didStart = await wait(started)
        XCTAssertTrue(didStart)
        await start(loads, { Handle("good") }).value
        release.signal()
        await first.value
        XCTAssertEqual(installed, ["good"])
        XCTAssertTrue(failures.isEmpty)
    }
}
