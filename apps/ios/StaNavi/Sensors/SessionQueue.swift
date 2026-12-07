import Foundation

/// Serialises every `KnzSession` call on a dedicated background queue and hops
/// async completions back to the main queue so UI updates stay main-isolated.
final class SessionQueue: JSONCaller, Closeable, @unchecked Sendable {
    private let queue = DispatchQueue(label: "dev.kanizu.nav.session", qos: .userInteractive)
    private let session: JSONCaller
    private let onClose: () -> Void
    private var isClosed = false

    init(session: JSONCaller, onClose: (() -> Void)? = nil) {
        self.session = session
        self.onClose = onClose ?? { (session as? Closeable)?.close() }
    }

    convenience init(session: Knz.Session) {
        self.init(session: session, onClose: { session.close() })
    }

    func call(_ method: String, _ payload: String) throws -> String {
        try callSync(method, payload)
    }

    func callSync(_ method: String, _ payload: String) throws -> String {
        try queue.sync {
            guard !isClosed else { throw KnzError(code: "closed", message: "session is closed") }
            return try session.call(method, payload)
        }
    }

    func callAsync(_ method: String, _ payload: String, completion: @escaping (Result<String, Error>) -> Void) {
        queue.async {
            let outcome: Result<String, Error>
            if self.isClosed {
                outcome = .failure(KnzError(code: "closed", message: "session is closed"))
            } else {
                do {
                    outcome = .success(try self.session.call(method, payload))
                } catch {
                    outcome = .failure(error)
                }
            }
            DispatchQueue.main.async {
                completion(outcome)
            }
        }
    }

    /// Drains every already-queued call on the serial queue before closing the underlying
    /// session, preventing `knz_session_free` from racing an in-flight `knz_session_call`.
    func close() {
        queue.sync {
            guard !isClosed else { return }
            isClosed = true
            onClose()
        }
    }
}
