import Foundation

/// A value holding native handles, freed by `close()`.
protocol Closeable: AnyObject {
    func close()
}

/// Builds closeable values on `worker`, where the latest request wins.
/// Starting a load cancels the one before it. A value that is built but not
/// handed to `install`, because a newer load or `cancel()` superseded its own,
/// is closed. Main actor only: `start`, `cancel`, `install` and `failed` all
/// run there, so a supersession can never race an install.
///
/// Builds run one at a time, so rapid picks never decode several packages at
/// once; a build superseded before its turn comes is skipped, not run.
@MainActor
final class LatestLoad<T: Closeable> {
    private let worker: DispatchQueue
    private var current: (task: Task<Void, Never>, superseded: LoadFlag)?

    /// Native builds block their thread (opening a package hashes every byte), so they run on a
    /// serial dispatch queue rather than on Swift's cooperative pool.
    init(worker: DispatchQueue = DispatchQueue(label: "dev.kanizu.nav.load", qos: .userInitiated)) {
        self.worker = worker
    }

    @discardableResult
    func start(build: @escaping @Sendable () throws -> T, install: @escaping (T) -> Void, failed: @escaping (Error) -> Void) -> Task<Void, Never> {
        cancel()
        let worker = self.worker
        let superseded = LoadFlag()
        let task = Task { @MainActor in
            // A native build cannot be interrupted: a cancelled load still waits for it, then frees the result.
            let result: Result<T, Error>? = await withCheckedContinuation { continuation in
                worker.async {
                    // Superseded while it waited its turn: nothing to build.
                    guard !superseded.isRaised else { return continuation.resume(returning: nil) }
                    continuation.resume(returning: Result { try build() })
                }
            }
            switch result {
            case .none:
                return
            case .some(.success(let value)):
                if Task.isCancelled { value.close() } else { install(value) }
            case .some(.failure(let error)):
                if !Task.isCancelled { failed(error) }
            }
        }
        current = (task, superseded)
        return task
    }

    /// Cancels the load in flight, if any; what it builds is closed, and a build not yet begun never runs.
    func cancel() {
        current?.superseded.raise()
        current?.task.cancel()
        current = nil
    }
}

/// Raised on the main actor when a load is superseded, read on the worker.
private final class LoadFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var raised = false

    func raise() { lock.withLock { raised = true } }
    var isRaised: Bool { lock.withLock { raised } }
}
