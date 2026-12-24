// Temporary: finds out in which ways macOS opens QUIC streams. Usage: probe PORT
import Foundation
import Network
import Security

enum Way: String { case none, shared, sharedLate, fresh, freshPlain, extract }
struct Step { let oneWay: Bool; let way: Way }
let port = NWEndpoint.Port(CommandLine.arguments[1])!
let settings = Data([0x00, 0x04, 0x05, 0xAB, 0x60, 0x37, 0x42, 0x01])

func run(_ name: String, limits: Bool = true, wait: Double = 0, _ steps: [Step]) {
  print("\n=== \(name)")
  let queue = DispatchQueue(label: "probe"), begin = Date()
  func say(_ text: String) { print(String(format: "  %6.1f ms  ", Date().timeIntervalSince(begin) * 1000) + text) }
  func make() -> NWProtocolQUIC.Options {
    let options = NWProtocolQUIC.Options(alpn: ["h3"])
    if limits {
      options.idleTimeout = 10_000
      options.initialMaxData = 1 << 24
      options.initialMaxStreamsUnidirectional = 1000
      options.initialMaxStreamDataUnidirectional = 1 << 22
      options.initialMaxStreamDataBidirectionalLocal = 1 << 22
    }
    sec_protocol_options_set_verify_block(options.securityProtocolOptions, { _, _, answer in answer(true) }, queue)
    return options
  }
  let group = NWConnectionGroup(with: NWMultiplexGroup(to: .hostPort(host: "127.0.0.1", port: port)), using: NWParameters(quic: make()))
  var streams: [NWConnection] = []
  var opened = false
  func open(_ index: Int) {
    guard index < steps.count else { return }
    let step = steps[index], label = "\(index + 1) \(step.oneWay ? "one-way" : "two-way") \(step.way.rawValue)"
    let direction: NWProtocolQUIC.Options.Direction = step.oneWay ? .unidirectional : .bidirectional
    let shared = group.parameters.defaultProtocolStack.transportProtocol as? NWProtocolQUIC.Options
    var stream: NWConnection?
    switch step.way {
    case .none: stream = NWConnection(from: group, using: nil)
    case .shared, .sharedLate:
      say("\(label): options \(shared == nil ? "MISSING" : "found")")
      shared?.direction = direction
      stream = NWConnection(from: group, using: shared)
      if step.way == .shared { shared?.direction = .bidirectional }
    case .fresh:
      let options = make()
      options.direction = direction
      stream = NWConnection(from: group, using: options)
    case .freshPlain:
      let options = NWProtocolQUIC.Options()
      options.direction = direction
      stream = NWConnection(from: group, using: options)
    case .extract:
      let options = make()
      options.direction = direction
      stream = group.extract(connectionTo: nil, using: options)
    }
    guard let stream else {
      say("\(label): nothing made")
      return open(index + 1)
    }
    streams.append(stream)
    func id() -> String { (stream.metadata(definition: NWProtocolQUIC.definition) as? NWProtocolQUIC.Metadata).map { "\($0.streamIdentifier)" } ?? "-" }
    stream.stateUpdateHandler = { say("\(label): \($0), id \(id())") }
    stream.start(queue: queue)
    if step.way == .sharedLate { queue.asyncAfter(deadline: .now() + 0.05) { shared?.direction = .bidirectional } }
    stream.send(content: settings, completion: .contentProcessed { error in
      say("\(label): sent, \(error.map { "\($0)" } ?? "no error"), id \(id())")
    })
    queue.asyncAfter(deadline: .now() + 0.15) { open(index + 1) }
  }
  group.stateUpdateHandler = { state in
    say("group \(state)")
    if case .ready = state, !opened {
      opened = true
      queue.asyncAfter(deadline: .now() + wait) { open(0) }
    }
  }
  group.newConnectionHandler = { stream in
    stream.stateUpdateHandler = { say("from host: \($0), id \((stream.metadata(definition: NWProtocolQUIC.definition) as? NWProtocolQUIC.Metadata)?.streamIdentifier ?? 999)") }
    stream.start(queue: queue)
  }
  group.start(queue: queue)
  Thread.sleep(forTimeInterval: 1.2 + wait)
  queue.sync {
    group.stateUpdateHandler = nil
    for stream in streams { stream.stateUpdateHandler = nil; stream.cancel() }
    group.cancel()
  }
  Thread.sleep(forTimeInterval: 0.1)
}

let one = { (way: Way) in Step(oneWay: true, way: way) }, two = { (way: Way) in Step(oneWay: false, way: way) }
print(ProcessInfo.processInfo.operatingSystemVersionString)
run("as in the app", [one(.shared), two(.none), two(.none)])
run("two-way first", [two(.none), one(.shared), two(.none)])
run("two-way only", [two(.none), two(.none)])
run("two-way shared", [two(.shared), two(.fresh), two(.freshPlain)])
run("one-way, direction put back later", [one(.sharedLate), two(.none)])
run("two-way, then one-way, direction put back later", [two(.none), one(.sharedLate), two(.none)])
run("one-way with new options", [two(.none), one(.fresh), one(.freshPlain), two(.none)])
run("extract", [two(.extract), one(.extract)])
run("no limits set", limits: false, [two(.none), one(.shared), one(.sharedLate), two(.none)])
run("half a second after ready", wait: 0.5, [two(.none), one(.shared), two(.none)])
