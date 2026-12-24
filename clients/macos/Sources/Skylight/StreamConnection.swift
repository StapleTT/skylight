import Foundation
import Network
import QuartzCore
import SkylightCore
import os

/// Why a stream ended or never started.
enum StreamFailure: Error {
  /// The host showed another certificate than when it was paired.
  case changed
  /// The host does not know this Mac any more.
  case unpaired
  case message(String)
}

/// A stream from a skylight host over WebTransport, which connects again when it drops. Callbacks run on `queue`.
final class StreamConnection {
  /// Without an answer for this long, the host is gone. The first one on a connection may take longer, as the host may have to change its screens.
  private static let silence = Duration.seconds(5), firstSilence = Duration.seconds(20)

  let queue = DispatchQueue(label: "skylight.connection", qos: .userInteractive)
  /// The stream runs, for the first time or again.
  var onStarted: () -> Void = {}
  /// The connection dropped and is being restored.
  var onDropped: () -> Void = {}
  /// A frame to decode, in the right order. Returns false when the decoder needs a key frame to go on.
  var onFrame: (HostMessage) -> Bool = { _ in true }
  /// An Opus packet, in the right order.
  var onSound: (Data) -> Void = { _ in }
  var onClipboard: (String) -> Void = { _ in }
  /// The host's cursor changed to a state named as in CSS.
  var onCursor: (String) -> Void = { _ in }
  var onEnded: (StreamFailure) -> Void = { _ in }

  /// Only touched on `queue`.
  private(set) var clock = ClockSync()
  private var frames = FrameOrder()
  private var sounds = SoundOrder()
  private var lastCursor: UInt32?
  private var asked: ContinuousClock.Instant?  // when the oldest ping without an answer went out; also counts sleep
  private var answered = false
  private var attempt = 0
  private var transport: Transport?
  private var running = false  // now
  private var started = false  // at least once
  private var ended = false
  private var retry = RetryPlan()
  private var request: StreamRequest
  private var way: Way?
  /// The transport while the stream runs. Input goes to it from the main thread, so it does not wait for the decoder.
  private let live = OSAllocatedUnfairLock<Transport?>(uncheckedState: nil)
  private let address: HostAddress
  private let secret: String
  private let trust: PinnedSession
  private let session: URLSession

  /// How to reach the stream, as the host tells it.
  private struct Way: Decodable {
    /// SHA-256 of the certificate there.
    let fingerprint: [UInt8]
    let address: String?
  }

  init(address: HostAddress, fingerprint: String, secret: String, request: StreamRequest) {
    self.address = address
    self.secret = secret
    self.request = request
    trust = PinnedSession(fingerprint: fingerprint)
    session = trust.session(timeout: 5)
  }

  func start() { queue.async { self.connect() } }

  private func connect() {
    attempt += 1
    let current = attempt
    clock = ClockSync()
    frames = FrameOrder()
    sounds = SoundOrder()
    lastCursor = nil
    asked = nil
    answered = false
    guard let url = URL(string: "https://\(address.authority)/way") else { return end(.message("That address is not valid.")) }
    // The host tells this where it has the certificate it was paired with.
    session.dataTask(with: url) { data, _, error in
      self.queue.async {
        guard !self.ended, current == self.attempt else { return }
        if self.trust.sawAnother { return self.end(.changed) }
        let found = data.flatMap { try? JSONDecoder().decode(Way.self, from: $0) }
        // It rarely changes, so an earlier one does as well.
        guard let way = found ?? self.way else { return self.lost(error.map(explain) ?? PairingClient.nonsense) }
        self.way = way
        self.open(way)
      }
    }.resume()
  }

  private func open(_ way: Way) {
    // The host only listens on IPv4, and a name can stand for more than that.
    let isNumeric = IPv4Address(address.host) != nil || address.host.contains(":")
    let host = isNumeric ? address.host.trimmingCharacters(in: ["[", "]"]) : way.address ?? address.host
    // Coming back must not push aside a device that took over meanwhile.
    let hello = request.hello(secret: secret, again: started)
    let asking = request
    let transport = Transport(host: host, port: address.port, fingerprint: way.fingerprint, hello: hello, queue: queue)
    self.transport = transport
    transport.onLine = { [weak self, weak transport] line in
      let received = CACurrentMediaTime()
      guard let self, let transport, transport === self.transport else { return }
      self.heard(line, at: received, asking, transport)
    }
    transport.onMessage = { [weak self, weak transport] content in
      guard let self, let transport, transport === self.transport, let message = HostMessage(content) else { return }
      self.begin(asking, transport)
      self.heard(message)
    }
    transport.onEnd = { [weak self, weak transport] error in
      guard let self, transport === self.transport else { return }
      self.lost(error.map(explain) ?? "The connection was lost.")
    }
    transport.start()
    ask(transport, 0)
  }

  /// Ask for the host's clock, which also shows whether it is still there: a network that went away only goes quiet.
  private func ask(_ transport: Transport, _ count: Int) {
    guard !ended, transport === self.transport else { return }
    if let asked, ContinuousClock.now - asked > (count > 0 && !answered ? Self.firstSilence : Self.silence) {
      let error: Error = started ? URLError(.timedOut) : NWError.posix(.ETIMEDOUT)
      return lost(explain(error))
    }
    if asked == nil { asked = .now }
    let sent = transport.send("ping \(CACurrentMediaTime())")
    // The first few match the clocks sooner.
    queue.asyncAfter(deadline: .now() + (count < 4 ? 0.05 : 1)) { self.ask(transport, sent ? count + 1 : 0) }
  }

  /// The first word from the host means that the stream runs.
  private func begin(_ asked: StreamRequest, _ transport: Transport) {
    guard !running else { return }
    running = true
    started = true
    retry.succeeded()
    live.withLockUnchecked { $0 = transport }
    onStarted()
    if request != asked { transport.send(request.screen) }  // it changed meanwhile
  }

  private func heard(_ line: String, at received: Double, _ asking: StreamRequest, _ transport: Transport) {
    let parts = line.split(separator: " ", maxSplits: 1, omittingEmptySubsequences: false)
    let rest = parts.count > 1 ? String(parts[1]) : ""
    switch parts[0] {
    case "pong":
      let times = rest.split(separator: " ").compactMap { Double($0) }
      guard times.count == 2 else { return }
      clock.add(sent: times[0], received: received, host: times[1] / 1e6)
      asked = nil
      answered = true
      begin(asking, transport)
    case "clipboard":
      onClipboard(ClipboardText.unescape(rest))
    case "bye":
      if rest.hasPrefix("this device is not paired") { return end(.unpaired) }
      end(.message(rest.prefix(1).uppercased() + rest.dropFirst() + "."))
    default:
      break
    }
  }

  private func heard(_ message: HostMessage) {
    if message.isCursor {
      if let lastCursor, message.sequence <= lastCursor { return }
      lastCursor = message.sequence
      onCursor(message.cursorName)
    } else if message.isSound {
      sounds.add(message).forEach(onSound)
    } else {
      for frame in frames.add(message) {
        guard onFrame(frame) else {
          frames.reset()
          send("key")
          break
        }
        send("decoded \(frame.sequence)")
      }
    }
  }

  private func disconnect() {
    live.withLockUnchecked { $0 = nil }
    running = false
    let transport = transport
    self.transport = nil  // its last callbacks are ignored from here on
    transport?.close()
  }

  /// The connection is gone: try again if the stream ran before.
  private func lost(_ reason: String) {
    guard !ended else { return }
    let wasRunning = running
    disconnect()
    guard started, let wait = retry.next(at: CACurrentMediaTime()) else { return end(.message(reason)) }
    StreamController.log.notice("connection lost, retrying: \(reason, privacy: .public)")
    if wasRunning { onDropped() }
    queue.asyncAfter(deadline: .now() + wait) { if !self.ended { self.connect() } }
  }

  /// End the stream on purpose, so that the host need not wait for this Mac to come back.
  func close(done: @escaping () -> Void = {}) {
    queue.async {
      let transport = self.transport
      self.transport = nil
      self.end(nil)
      if let transport { transport.close(done: done) } else { done() }
    }
  }

  private func end(_ reason: StreamFailure?) {
    guard !ended else { return }
    ended = true
    disconnect()
    session.invalidateAndCancel()
    if let reason { onEnded(reason) }
  }

  /// Send a line, see `InputMessage`. Without a stream it is dropped.
  func send(_ line: String) { live.withLockUnchecked { $0 }?.send(line) }

  /// Put text on the host's clipboard.
  func sendClipboard(_ text: String) { send("clipboard " + ClipboardText.escape(text)) }

  /// The window has another size in pixels, or another scaling. A virtual screen follows it.
  func resize(_ wanted: StreamRequest) {
    queue.async {
      guard wanted != self.request else { return }
      self.request = wanted
      self.send(wanted.screen)
    }
  }
}
