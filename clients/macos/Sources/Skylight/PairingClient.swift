import Foundation
import SkylightCore

/// Pairs this Mac with a host: shows a code, then waits until the user enters it in the host's web UI.
enum PairingClient {
  struct Result {
    let name: String
    let fingerprint: String
    let token: String
  }

  struct Problem: LocalizedError {
    let errorDescription: String?
    init(_ text: String) { errorDescription = text }
  }

  private struct Answer: Decodable {
    var pairing_id: String?
    var nonce: String?
    var name: String?
    var state: String?
    var proof: String?
    var token: String?
  }

  static func pair(with address: HostAddress, onCode: @MainActor (PairingCode) -> Void) async throws -> Result {
    let trust = PinnedSession(fingerprint: nil)
    let configuration = URLSessionConfiguration.ephemeral
    configuration.timeoutIntervalForRequest = 8
    let session = URLSession(configuration: configuration, delegate: trust, delegateQueue: nil)
    defer { session.invalidateAndCancel() }

    let nonce = PairingCode.randomNonce()
    let mac = String(decoding: (Host.current().localizedName ?? "Mac").utf8.prefix(100), as: UTF8.self)
    let started = try await ask(session, address, ["name": mac, "commitment": PairingCode.sha256(Data(nonce.utf8))])
    guard let id = started.pairing_id, let hostNonce = started.nonce, PairingCode.isHex256(hostNonce), let fingerprint = trust.fingerprint else {
      throw Problem("This host gave an answer that skylight doesn't understand.")
    }
    let code = PairingCode(fingerprint: fingerprint, clientNonce: nonce, hostNonce: hostNonce)
    var shown = false
    var failures = 0
    while true {
      let answer: Answer
      do {
        answer = try await ask(session, address, ["pairing_id": id, "nonce": nonce])
        failures = 0
      } catch let error as URLError where error.code != .cancelled && failures < 3 && !trust.sawAnother {
        failures += 1  // a short network hiccup
        try await Task.sleep(for: .seconds(1))
        continue
      }
      switch answer.state {
      case "waiting":
        if !shown { await onCode(code) }
        shown = true
        try await Task.sleep(for: .seconds(1))
      case "paired":
        // Only the host the user typed the code into knows these digits.
        guard shown, answer.proof == code.proof, let token = answer.token, PairingCode.isHex256(token) else {
          throw Problem("This host could not prove that you entered the code there. Something may be intercepting the connection.")
        }
        return Result(name: started.name ?? address.host, fingerprint: fingerprint, token: token)
      default:
        throw Problem("The host did not accept the code. Check it and try again.")
      }
    }
  }

  private static func ask(_ session: URLSession, _ address: HostAddress, _ body: [String: String]) async throws -> Answer {
    guard let url = URL(string: "https://\(address.authority)/api/browser/pair") else { throw Problem("That address is not valid.") }
    var request = URLRequest(url: url)
    request.httpMethod = "POST"
    request.setValue("application/json", forHTTPHeaderField: "Content-Type")
    request.httpBody = try JSONEncoder().encode(body)
    let (data, response) = try await session.data(for: request)
    switch (response as? HTTPURLResponse)?.statusCode {
    case 200:
      return try JSONDecoder().decode(Answer.self, from: data)
    case 403:
      throw Problem("The host does not accept connections from this network.")
    default:
      throw Problem("This host can't pair right now. Make sure it runs an up-to-date skylight, then try again.")
    }
  }
}

/// Explain an error to the user.
func explain(_ error: Error) -> String {
  switch (error as? URLError)?.code {
  // macOS reports a blocked local network as being offline, also while it is still asking the user.
  case .notConnectedToInternet: "Can't reach the network. Allow skylight under Privacy & Security > Local Network, then try again."
  case .cannotFindHost, .dnsLookupFailed: "No host with that address was found."
  case .cannotConnectToHost, .timedOut: "The host doesn't answer. Check that it is on and running skylight."
  default: error.localizedDescription
  }
}
