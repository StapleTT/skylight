import CryptoKit
import Foundation
import Network
import Security

/// A WebTransport session with a host, over the system's own QUIC. Callbacks run on the queue, and `send` works from any thread.
public final class Transport: @unchecked Sendable {
  /// A line of text from the host.
  public var onLine: (String) -> Void = { _ in }
  /// Content of a one-way stream from the host. They overtake each other.
  public var onMessage: (Data) -> Void = { _ in }
  /// The connection is gone. Comes once, unless it was closed on purpose.
  public var onEnd: (Error?) -> Void = { _ in }

  private let queue: DispatchQueue
  private let group: NWConnectionGroup
  private let hello: String
  private var kept: [NWConnection] = []  // the session ends with them
  private var incoming: [ObjectIdentifier: (stream: NWConnection, content: Data)] = [:]
  private var rest = Data()  // of the last line
  private var ended = false
  private let lines = Locked<NWConnection?>(nil)

  /// - Parameters:
  ///   - host: Address of the host, best a numeric one.
  ///   - fingerprint: SHA-256 of the only certificate to accept.
  ///   - hello: The first lines to send.
  public init(host: String, port: Int, fingerprint: [UInt8], hello: String, queue: DispatchQueue) {
    self.queue = queue
    self.hello = hello
    let options = NWProtocolQUIC.Options(alpn: [WebTransport.alpn])
    options.idleTimeout = 10_000
    options.initialMaxData = 1 << 24
    options.initialMaxStreamsUnidirectional = 1000  // each frame and sound has its own
    options.initialMaxStreamDataUnidirectional = 1 << 22
    options.initialMaxStreamDataBidirectionalLocal = 1 << 22  // a copied text can be long
    let refuse = Locked<() -> Void>({})
    sec_protocol_options_set_verify_block(
      options.securityProtocolOptions,
      { _, trust, answer in
        // The first lines have the secret and are only sent after this, so an impostor never sees it.
        let chain = SecTrustCopyCertificateChain(sec_trust_copy_ref(trust).takeRetainedValue()) as? [SecCertificate]
        let isRight = chain?.first.map { Array(SHA256.hash(data: SecCertificateCopyData($0) as Data)) == fingerprint } ?? false
        answer(isRight)
        if !isRight { queue.async(execute: refuse.value) }  // the system would try again and tell nobody
      }, queue)
    let endpoint = NWEndpoint.hostPort(host: NWEndpoint.Host(host), port: NWEndpoint.Port(rawValue: UInt16(clamping: port)) ?? 1)
    group = NWConnectionGroup(with: NWMultiplexGroup(to: endpoint), using: NWParameters(quic: options))
    refuse.value = { [weak self] in self?.end(NWError.tls(errSSLXCertChainInvalid)) }
  }

  public func start() {
    // These keep the session alive until it ends.
    group.stateUpdateHandler = { state in
      switch state {
      case .ready: self.ask()
      case .waiting(let error), .failed(let error): self.end(error)
      case .cancelled: self.end(nil)
      default: break
      }
    }
    group.newConnectionHandler = { stream in
      stream.start(queue: self.queue)
      self.incoming[ObjectIdentifier(stream)] = (stream, Data())
      self.receive(stream)
    }
    group.start(queue: queue)
  }

  /// Send a line.
  ///
  /// - Returns: False when it was dropped, because the session is not there yet or not any more.
  @discardableResult
  public func send(_ line: String) -> Bool {
    guard let lines = lines.value else { return false }
    lines.send(content: Data((line + "\n").utf8), completion: .contentProcessed { _ in })
    return true
  }

  /// End the session on purpose, so that the host notices at once.
  public func close(done: @escaping () -> Void = {}) {
    queue.async {
      guard !self.ended, let lines = self.lines.value else {
        self.stop()
        return done()
      }
      self.ended = true
      var finished = false
      let finish = {
        if finished { return }
        finished = true
        self.stop()
        done()
      }
      lines.send(content: nil, contentContext: .finalMessage, isComplete: true, completion: .contentProcessed { _ in self.queue.async(execute: finish) })
      self.queue.asyncAfter(deadline: .now() + 0.5, execute: finish)  // the network may be gone
    }
  }

  private func stop() {
    ended = true
    lines.value = nil
    group.stateUpdateHandler = nil
    group.newConnectionHandler = nil
    for stream in kept + incoming.values.map({ $0.stream }) { stream.cancel() }
    kept = []
    incoming = [:]
    group.cancel()
  }

  private func end(_ error: Error?) {
    guard !ended else { return }
    stop()
    onEnd(error)
  }

  /// Open a stream and send its first bytes.
  private func open(_ direction: NWProtocolQUIC.Options.Direction, _ first: Data, sent: @escaping (NWConnection) -> Void = { _ in }) {
    var options: NWProtocolQUIC.Options?
    if direction == .unidirectional {
      // macOS 26 says that the network is down unless these are the group's own. The direction only counts while a stream is made.
      options = group.parameters.defaultProtocolStack.transportProtocol as? NWProtocolQUIC.Options
      options?.direction = .unidirectional
    }
    let made = NWConnection(from: group, using: options)
    options?.direction = .bidirectional
    guard let stream = made else { return end(nil) }
    kept.append(stream)
    stream.stateUpdateHandler = { [weak self] state in
      if case .failed(let error) = state { self?.end(error) }
    }
    stream.start(queue: queue)
    stream.send(content: first, completion: .contentProcessed { [weak self] error in
      guard let self, !self.ended else { return }
      if let error { self.end(error) } else { sent(stream) }
    })
  }

  private func ask() {
    guard kept.isEmpty else { return }
    open(.unidirectional, WebTransport.settings)
    open(.bidirectional, WebTransport.request) { asking in
      let session = (asking.metadata(definition: NWProtocolQUIC.definition) as? NWProtocolQUIC.Metadata)?.streamIdentifier ?? 0
      self.open(.bidirectional, WebTransport.start(session: session) + Data(self.hello.utf8)) { lines in
        self.lines.value = lines
        self.listen(lines)
      }
    }
  }

  private func listen(_ stream: NWConnection) {
    stream.receive(minimumIncompleteLength: 1, maximumLength: 1 << 16) { [weak self] data, _, isComplete, error in
      guard let self, !self.ended else { return }
      self.rest += data ?? Data()
      while let end = self.rest.firstIndex(of: 10) {
        let line = String(decoding: self.rest[..<end], as: UTF8.self)
        self.rest = Data(self.rest[(end + 1)...])
        self.onLine(line)
        if self.ended { return }
      }
      if isComplete || error != nil { self.end(error) } else { self.listen(stream) }
    }
  }

  private func receive(_ stream: NWConnection) {
    let id = ObjectIdentifier(stream)
    stream.receive(minimumIncompleteLength: 1, maximumLength: 1 << 20) { [weak self] data, _, isComplete, error in
      guard let self, !self.ended else { return }
      if let data { self.incoming[id]?.content.append(data) }
      guard isComplete || error != nil else { return self.receive(stream) }
      let content = self.incoming.removeValue(forKey: id)?.content
      stream.cancel()
      // After an error the rest is missing: the host gave this one up.
      if error == nil, let content = content.flatMap(WebTransport.content) { self.onMessage(content) }
    }
  }
}

/// A value for several threads.
final class Locked<Value>: @unchecked Sendable {
  private let lock = NSLock()
  private var stored: Value

  init(_ value: Value) { stored = value }

  var value: Value {
    get { lock.withLock { stored } }
    set { lock.withLock { stored = newValue } }
  }
}
