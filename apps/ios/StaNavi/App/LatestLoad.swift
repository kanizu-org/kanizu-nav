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
@MainActor
final class LatestLoad<T: Closeable> {
    private let worker: DispatchQueue
    private var current: Task<Void, Never>?

    /// Native builds block their thread (opening a package hashes every byte), so they run on a
    /// dispatch queue rather than on Swift's cooperative pool.
    init(worker: DispatchQueue = DispatchQueue(label: "dev.kanizu.nav.load", qos: .userInitiated, attributes: .concurrent)) {
        self.worker = worker
    }

    @discardableResult
    func start(build: @escaping @Sendable () throws -> T, install: @escaping (T) -> Void, failed: @escaping (Error) -> Void) -> Task<Void, Never> {
        current?.cancel()
        let worker = self.worker
        let task = Task { @MainActor in
            // A native build cannot be interrupted: a cancelled load still waits for it, then frees the result.
            let result: Result<T, Error> = await withCheckedContinuation { continuation in
                worker.async { continuation.resume(returning: Result { try build() }) }
            }
            switch result {
            case .success(let value):
                if Task.isCancelled { value.close() } else { install(value) }
            case .failure(let error):
                if !Task.isCancelled { failed(error) }
            }
        }
        current = task
        return task
    }

    /// Cancels the load in flight, if any; what it builds is closed.
    func cancel() {
        current?.cancel()
        current = nil
    }
}
