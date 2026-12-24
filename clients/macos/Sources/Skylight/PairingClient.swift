import Foundation
import Network
import SkylightCore

/// Pairs this Mac with a host by the code that the host shows. Only the certificate it showed first is accepted.
final class PairingClient {
  struct Result {
    /// What the computer calls itself.
    let name: String?
    let fingerprint: String
    let secret: String
  }

  struct Problem: LocalizedError {
    let errorDescription: String?
    init(_ text: String) { errorDescription = text }
  }

  static let nonsense = "This host gave an answer that skylight doesn't understand. Make sure it runs an up-to-date skylight."

  private struct Answer: Decodable {
    var error: String?
    var secret: String?
    var name: String?
  }

  private let address: HostAddress
  private let trust = PinnedSession(fingerprint: nil)
  private let session: URLSession

  init(address: HostAddress) {
    self.address = address
    session = trust.session(timeout: 8)
  }

  deinit { session.invalidateAndCancel() }

  /// Make the host show a new code.
  func showCode() async throws { _ = try await ask("code", [:]) }

  /// Pair with the code that the host shows.
  func pair(code: String) async throws -> Result {
    let answer = try await ask("devices", ["code": code, "name": Host.current().localizedName ?? "Mac"])
    guard let secret = answer.secret, !secret.isEmpty, let fingerprint = trust.fingerprint else { throw Problem(Self.nonsense) }
    return Result(name: answer.name, fingerprint: fingerprint, secret: secret)
  }

  private func ask(_ what: String, _ body: [String: String]) async throws -> Answer {
    guard let url = URL(string: "https://\(address.authority)/api/\(what)") else { throw Problem("That address is not valid.") }
    var request = URLRequest(url: url)
    request.httpMethod = "POST"
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    request.httpBody = try JSONEncoder().encode(body)
    let (data, response) = try await session.data(for: request)
    let status = (response as? HTTPURLResponse)?.statusCode ?? 0
    if status == 204 { return Answer() }
    guard let answer = try? JSONDecoder().decode(Answer.self, from: data) else { throw Problem(Self.nonsense) }
    guard status == 200 else { throw Problem(answer.error ?? Self.nonsense) }
    return answer
  }
}

/// Explain an error to the user.
func explain(_ error: Error) -> String {
  if let error = error as? NWError {
    switch error {
    case .tls: return "The host's certificate for the stream is not the one it announced."
    case .posix(.ENETDOWN), .posix(.ENETUNREACH), .posix(.EHOSTUNREACH): return explain(URLError(.notConnectedToInternet))
    case .posix(.ECONNREFUSED), .posix(.ETIMEDOUT): return "The host answers, but its stream doesn't. A firewall may be blocking UDP."
    default: return "The connection was lost."
    }
  }
  switch (error as? URLError)?.code {
  // macOS reports a blocked local network as being offline, also while it is still asking the user.
  case .notConnectedToInternet: return "Can't reach the network. Allow skylight under Privacy & Security > Local Network, then try again."
  case .cannotFindHost, .dnsLookupFailed: return "No host with that address was found."
  case .cannotConnectToHost, .timedOut: return "The host doesn't answer. Check that it is on and running skylight."
  default: return error.localizedDescription
  }
}
