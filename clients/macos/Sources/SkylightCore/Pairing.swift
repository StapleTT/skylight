import CryptoKit
import Foundation

/// The code shown while pairing, as described in the host's `src/browser/pairing.h`.
///
/// The host can work out the first four digits only if it holds the certificate this Mac was shown. It learns the last four
/// only from the user, and has to send them back.
public struct PairingCode: Equatable {
  public let check: String
  public let proof: String

  /// Fingerprint and random values are 64 uppercase hexadecimal digits.
  public init(fingerprint: String, clientNonce: String, hostNonce: String, proof: String = PairingCode.randomProof()) {
    let hash = SHA256.hash(data: Data("skylight pairing \(fingerprint) \(clientNonce) \(hostNonce)".utf8))
    let number = hash.prefix(4).reduce(UInt32(0)) { $0 << 8 | UInt32($1) }
    check = String(format: "%04u", number % 10000)
    self.proof = proof
  }

  public static func randomProof() -> String { String(format: "%04d", Int.random(in: 0..<10000)) }

  /// A random value to pair with.
  public static func randomNonce() -> String { hex((0..<32).map { _ in UInt8.random(in: 0...255) }) }

  /// SHA-256 hash as uppercase hexadecimal digits.
  public static func sha256(_ data: Data) -> String { hex(SHA256.hash(data: data)) }

  public static func isHex256(_ text: String) -> Bool { text.utf8.count == 64 && text.utf8.allSatisfy { "0123456789ABCDEF".utf8.contains($0) } }

  private static func hex(_ bytes: some Sequence<UInt8>) -> String { bytes.map { String(format: "%02X", $0) }.joined() }
}
