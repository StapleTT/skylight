import Foundation
import Network
import Observation
import SkylightCore

/// Hosts on the home page: the saved ones, and those found on the local network.
@MainActor @Observable
final class HostStore {
  /// Test runs keep their hosts apart from the user's.
  nonisolated static let testing: Bool = {
    #if DEBUG
      ProcessInfo.processInfo.environment["SKYLIGHT_TEST_HOST"] != nil
    #else
      false
    #endif
  }()

  private(set) var hosts: [SavedHost] = [] {
    didSet { defaults.set(try? JSONEncoder().encode(hosts), forKey: "hosts") }
  }
  /// Addresses that answered last time.
  private(set) var online: Set<HostAddress> = []
  private var announced: [FoundHost] = []
  @ObservationIgnored private let browser = HostBrowser()
  @ObservationIgnored private let defaults = testing ? UserDefaults(suiteName: "skylight.test")! : .standard

  /// Hosts found on the network that are not saved.
  var found: [FoundHost] { announced.filter { found in !hosts.contains { found.matches($0.address) } } }

  init() {
    if let data = defaults.data(forKey: "hosts"), let saved = try? JSONDecoder().decode([SavedHost].self, from: data) {
      hosts = saved
    } else {
      importSignIn()
    }
    browser.onChange = { [weak self] found in self?.announced = found }
    browser.start()
  }

  /// Keep the host of versions before pairing, and drop the password they saved.
  private func importSignIn() {
    guard let text = defaults.string(forKey: "host"), let address = HostAddress(text) else { return }
    hosts = [SavedHost(name: address.host, address: address)]
    Keychain.deletePassword(authority: address.authority, user: defaults.string(forKey: "user") ?? "")
    for key in ["host", "user", "trust." + address.authority] { defaults.removeObject(forKey: key) }
  }

  /// Save a host after pairing, or update the one it was paired as. Returns nil when the keychain refused the token.
  func save(_ host: SavedHost, paired result: PairingClient.Result) -> SavedHost? {
    var host = host
    // The user may add an address that is already here.
    if let known = hosts.first(where: { $0.id == host.id || $0.address == host.address }) {
      if known.id != host.id {
        host.name = known.name
        host.bitrateKbps = known.bitrateKbps
      }
      host.id = known.id
    }
    host.fingerprint = result.fingerprint
    guard Keychain.save(result.token, for: host.id) else { return nil }
    if let index = hosts.firstIndex(where: { $0.id == host.id }) { hosts[index] = host } else { hosts.append(host) }
    return host
  }

  func rename(_ host: SavedHost, to name: String) {
    let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !name.isEmpty, let index = hosts.firstIndex(where: { $0.id == host.id }) else { return }
    hosts[index].name = name
  }

  func setBitrate(_ kbps: Int?, for host: SavedHost) {
    guard let index = hosts.firstIndex(where: { $0.id == host.id }) else { return }
    hosts[index].bitrateKbps = kbps
  }

  func remove(_ host: SavedHost) {
    Keychain.delete(host.id)
    hosts.removeAll { $0.id == host.id }
  }

  /// Keep `online` current until cancelled.
  func watch() async {
    while !Task.isCancelled {
      let addresses = Set(hosts.map(\.address))
      let answered = await withTaskGroup(of: HostAddress?.self) { group in
        for address in addresses { group.addTask { await Self.answers(address) ? address : nil } }
        return await group.reduce(into: Set<HostAddress>()) { if let address = $1 { $0.insert(address) } }
      }
      if online != answered { online = answered }
      try? await Task.sleep(for: .seconds(4))
    }
  }

  private nonisolated static func answers(_ address: HostAddress) async -> Bool {
    guard let port = NWEndpoint.Port(rawValue: UInt16(clamping: address.port)) else { return false }
    let host = address.host.trimmingCharacters(in: ["[", "]"])
    let connection = NWConnection(host: NWEndpoint.Host(host), port: port, using: .tcp)
    let states = AsyncStream<Bool> { stream in
      connection.stateUpdateHandler = { state in
        switch state {
        case .ready: stream.yield(true)
        case .failed, .waiting: stream.yield(false)
        default: return
        }
        stream.finish()
      }
      connection.start(queue: .global(qos: .utility))
      DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + 3) { stream.finish() }
    }
    defer { connection.cancel() }
    for await answered in states { return answered }
    return false
  }
}

/// Finds the hosts that announce themselves as Moonlight servers, which skylight does too.
///
/// NetService is deprecated, but its replacement does not tell a service's host name, and numeric addresses change.
private final class HostBrowser: NSObject, NetServiceBrowserDelegate, NetServiceDelegate {
  var onChange: ([FoundHost]) -> Void = { _ in }
  private let browser = NetServiceBrowser()
  private var services: [NetService] = []

  func start() {
    browser.delegate = self
    browser.searchForServices(ofType: "_nvstream._tcp.", inDomain: "local.")
  }

  func netServiceBrowser(_: NetServiceBrowser, didFind service: NetService, moreComing _: Bool) {
    services.append(service)
    service.delegate = self
    service.resolve(withTimeout: 5)
  }

  func netServiceBrowser(_: NetServiceBrowser, didRemove service: NetService, moreComing _: Bool) {
    services.removeAll { $0 == service }
    report()
  }

  func netServiceDidResolveAddress(_: NetService) { report() }

  private func report() {
    let found = services.compactMap { service -> FoundHost? in
      guard var host = service.hostName, service.port > 0 else { return nil }
      if host.hasSuffix(".") { host.removeLast() }
      // The announced port is the Moonlight one; the web UI is next to it.
      return FoundHost(name: service.name, address: HostAddress(host: host, port: service.port + 1), numeric: service.addresses?.compactMap(Self.numeric) ?? [])
    }
    onChange(found.sorted { $0.name < $1.name })
  }

  private static func numeric(_ address: Data) -> String? {
    var text = [CChar](repeating: 0, count: Int(NI_MAXHOST))
    let result = address.withUnsafeBytes { bytes in
      getnameinfo(bytes.assumingMemoryBound(to: sockaddr.self).baseAddress, socklen_t(address.count), &text, socklen_t(text.count), nil, 0, NI_NUMERICHOST)
    }
    return result == 0 ? String(cString: text) : nil
  }
}
