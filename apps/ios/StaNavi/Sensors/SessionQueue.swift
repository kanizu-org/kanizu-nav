import Foundation

final class SessionQueue {
    private let queue = DispatchQueue(label: "dev.kanizu.nav.session", qos: .userInteractive)
    private let session: JSONCaller

    init(session: JSONCaller) {
        self.session = session
    }

    func callAsync(_ method: String, _ payload: String, completion: @escaping @Sendable (Result<String, Error>) -> Void) {
        queue.async { [session] in
            do {
                let result = try session.call(method, payload)
                completion(.success(result))
            } catch {
                completion(.failure(error))
            }
        }
    }

    func callSync(_ method: String, _ payload: String) throws -> String {
        try session.call(method, payload)
    }
}
