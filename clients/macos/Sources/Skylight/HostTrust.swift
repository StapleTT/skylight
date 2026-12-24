import CryptoKit
import Foundation
import Security
import SkylightCore

/// Session delegate that accepts one certificate only: the pinned one, or without a pin the first it sees.
///
/// Hosts sign their own certificates. Pairing is what ties the first one seen to the right host.
final class PinnedSession: NSObject, URLSessionDelegate {
  private let lock = NSLock()
  private var pinned: String?
  private var refused = false

  init(fingerprint: String?) { pinned = fingerprint }

  /// Certificate in use, once connected.
  var fingerprint: String? { lock.withLock { pinned } }
  /// Whether the host showed another certificate.
  var sawAnother: Bool { lock.withLock { refused } }

  /// A session that keeps nothing on disk. The caller has to invalidate it.
  func session(timeout: Double) -> URLSession {
    let configuration = URLSessionConfiguration.ephemeral
    configuration.timeoutIntervalForRequest = timeout
    configuration.connectionProxyDictionary = [:]
    configuration.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
    return URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
  }

  /// Decide on a challenge. Nothing is sent to the host before this.
  func answer(_ challenge: URLAuthenticationChallenge) -> (URLSession.AuthChallengeDisposition, URLCredential?) {
    guard challenge.protectionSpace.authenticationMethod == NSURLAuthenticationMethodServerTrust else { return (.performDefaultHandling, nil) }
    guard let trust = challenge.protectionSpace.serverTrust, let chain = SecTrustCopyCertificateChain(trust) as? [SecCertificate], let leaf = chain.first
    else { return (.cancelAuthenticationChallenge, nil) }
    let shown = SHA256.hash(data: SecCertificateCopyData(leaf) as Data).map { String(format: "%02X", $0) }.joined()
    let accepted = lock.withLock {
      if pinned == nil { pinned = shown }
      refused = refused || pinned != shown
      return pinned == shown
    }
    return accepted ? (.useCredential, URLCredential(trust: trust)) : (.cancelAuthenticationChallenge, nil)
  }

  func urlSession(_: URLSession, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
    answer(challenge)
  }
}

/// Secrets from pairing in the login keychain, one per saved host.
enum Keychain {
  private static func query(_ host: UUID) -> [CFString: Any] {
    [kSecClass: kSecClassGenericPassword, kSecAttrService: HostStore.testing ? "skylight.test" : "skylight pairing", kSecAttrAccount: host.uuidString]
  }

  static func secret(for host: UUID) -> String? {
    var item: CFTypeRef?
    let search = query(host).merging([kSecReturnData: true]) { $1 }
    guard SecItemCopyMatching(search as CFDictionary, &item) == errSecSuccess, let data = item as? Data else { return nil }
    return String(data: data, encoding: .utf8)
  }

  /// Returns whether the secret was saved.
  static func save(_ secret: String, for host: UUID) -> Bool {
    delete(host)
    return SecItemAdd(query(host).merging([kSecValueData: Data(secret.utf8)]) { $1 } as CFDictionary, nil) == errSecSuccess
  }

  static func delete(_ host: UUID) { SecItemDelete(query(host) as CFDictionary) }
}
