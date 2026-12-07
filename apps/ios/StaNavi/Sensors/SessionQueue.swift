import Foundation

/// Serialises every `KnzSession` call on a dedicated background queue and hops
/// async completions back to the main queue so UI updates stay main-isolated.
final class SessionQueue: JSONCaller, @unchecked Sendable {
    private let queue = DispatchQueue(label: "dev.kanizu.nav.session", qos: .userInteractive)
    private let session: JSONCaller

    init(session: JSONCaller) {
        self.session = session
    }

    func call(_ method: String, _ payload: String) throws -> String {
        try callSync(method, payload)
    }

    func callSync(_ method: String, _ payload: String) throws -> String {
        try queue.sync {
            try session.call(method, payload)
        }
    }

    func callAsync(_ method: String, _ payload: String, completion: @escaping (Result<String, Error>) -> Void) {
        queue.async { [session] in
            let outcome: Result<String, Error>
            do {
                outcome = .success(try session.call(method, payload))
            } catch {
                outcome = .failure(error)
            }
            DispatchQueue.main.async {
                completion(outcome)
            }
        }
    }
}
