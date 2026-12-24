import Foundation

/// A host on the home page.
public struct SavedHost: Codable, Equatable, Identifiable {
  public var id: UUID
  public var name: String
  public var address: HostAddress
  /// Certificate the host had when it was paired, or nil when it is not paired.
  public var fingerprint: String?
  /// Highest video bitrate, or nil for the one in the settings.
  public var limitMbps: Int?

  public init(id: UUID = UUID(), name: String, address: HostAddress, fingerprint: String? = nil) {
    self.id = id
    self.name = name
    self.address = address
    self.fingerprint = fingerprint
  }
}

/// A host that announces itself on the local network.
public struct FoundHost: Equatable, Identifiable {
  public let name: String
  public let address: HostAddress
  /// Its numeric addresses, to recognize a host saved by one of them.
  public let numeric: [String]

  public init(name: String, address: HostAddress, numeric: [String] = []) {
    self.name = name
    self.address = address
    self.numeric = numeric
  }

  public var id: String { address.authority }

  public func matches(_ other: HostAddress) -> Bool {
    other.port == address.port && ([address.host] + numeric).contains { $0.caseInsensitiveCompare(other.host) == .orderedSame }
  }
}
