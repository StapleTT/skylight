import Foundation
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

/// A stream from a skylight host over a WebSocket, which connects again when it drops. Callbacks run on `queue`.
final class StreamConnection: NSObject, URLSessionWebSocketDelegate {
  let queue = DispatchQueue(label: "skylight.connection", qos: .userInteractive)
  /// The stream runs, for the first time or again.
  var onStarted: () -> Void = {}
  /// The connection dropped and is being restored.
  var onDropped: () -> Void = {}
  var onMedia: (MediaMessage) -> Void = { _ in }
  var onClipboard: (String) -> Void = { _ in }
  /// The host's cursor changed to a state named as in CSS.
  var onCursor: (String) -> Void = { _ in }
  var onEnded: (StreamFailure) -> Void = { _ in }

  /// Only touched on `queue`.
  private(set) var clock = ClockSync()
  private var clockSent: [Int: Double] = [:]
  private var timer: DispatchSourceTimer?
  private var task: URLSessionWebSocketTask?
  private var session: URLSession?
  private var request: SessionRequest?
  private var token = ""
  private var started = false  // at least once
  private var closing = false  // on purpose
  private var ended = false
  private var retry = RetryPlan()
  private var heard = ContinuousClock.now  // also counts sleep, after which the connection is rarely any good
  /// The task while the stream runs. Input goes to it from the main thread, so it does not wait for the decoder.
  private let live = OSAllocatedUnfairLock<URLSessionWebSocketTask?>(uncheckedState: nil)
  private var clipboard = ClipboardText.Joiner()
  private let address: HostAddress

  private let trust: PinnedSession

  init(address: HostAddress, fingerprint: String) {
    self.address = address
    trust = PinnedSession(fingerprint: fingerprint)
  }

  func start(_ request: SessionRequest, token: String) {
    queue.async {
      self.request = request
      self.token = token
      self.connect()
    }
  }

  private func connect() {
    guard let url = URL(string: "wss://\(address.authority)/api/browser/stream") else { return end(.message("That address is not valid.")) }
    // Coming back must not push aside a device that took over meanwhile.
    request?.resume_only = started
    clock = ClockSync()  // the host counts from the start of each connection
    clockSent = [:]
    clipboard = ClipboardText.Joiner()
    heard = .now
    var upgrade = URLRequest(url: url, timeoutInterval: 10)
    upgrade.setValue("https://" + address.authority, forHTTPHeaderField: "Origin")
    upgrade.setValue("Bearer " + token, forHTTPHeaderField: "Authorization")

    let callbacks = OperationQueue()
    callbacks.underlyingQueue = queue
    callbacks.maxConcurrentOperationCount = 1
    let session = URLSession(configuration: .ephemeral, delegate: self, delegateQueue: callbacks)
    let task = session.webSocketTask(with: upgrade)
    task.maximumMessageSize = 32 << 20  // a keyframe can pass the 1 MB default
    self.session = session
    self.task = task
    task.resume()
    if let body = try? JSONEncoder().encode(request) { task.send(.string(String(decoding: body, as: UTF8.self))) { _ in } }
    receive(task)

    let timer = DispatchSource.makeTimerSource(queue: queue)
    timer.schedule(deadline: .now() + 1, repeating: 1)
    timer.setEventHandler { [weak self] in self?.check() }
    timer.resume()
    self.timer = timer
  }

  /// Runs once a second. A network that went away does not close the connection, it only goes quiet.
  private func check() {
    let running = live.withLockUnchecked { $0 != nil }
    if ContinuousClock.now - heard > .seconds(running ? 5 : 10) { return lost(explain(URLError(.timedOut))) }
    if running { askClock() }  // the host always answers this
  }

  private func disconnect() {
    timer?.cancel()
    timer = nil
    live.withLockUnchecked { $0 = nil }
    task = nil  // its last callbacks are ignored from here on
    session?.invalidateAndCancel()
    session = nil
  }

  /// The connection is gone: try again if the stream ran before.
  private func lost(_ reason: String) {
    let wasLive = live.withLockUnchecked { $0 != nil }
    guard !ended else { return }
    if closing { return end(nil) }
    guard started, let wait = retry.next(at: CACurrentMediaTime()) else { return end(.message(reason)) }
    disconnect()
    StreamController.log.notice("connection lost, retrying: \(reason, privacy: .public)")
    if wasLive { onDropped() }
    queue.asyncAfter(deadline: .now() + wait) { if !self.ended { self.connect() } }
  }

  /// End the stream on purpose, so the host restores its monitors at once instead of waiting for a reconnect.
  func close(done: @escaping () -> Void = {}) {
    queue.async {
      self.closing = true
      guard !self.ended, let task = self.task else {
        self.end(nil)
        return done()
      }
      var finished = false
      let finish = {
        if finished { return }
        finished = true
        self.end(nil)
        done()
      }
      task.send(.string(#"{"type":"disconnect"}"#)) { _ in self.queue.async(execute: finish) }
      self.queue.asyncAfter(deadline: .now() + 1, execute: finish)  // the network may be gone
    }
  }

  /// Ask for a frame that decodes on its own.
  func requestKeyframe() { send(["type": "keyframe"]) }

  func send(_ input: InputMessage) { live.withLockUnchecked { $0 }?.send(.data(input.data)) { _ in } }

  func sendClipboard(_ text: String) {
    let pieces = ClipboardText.chunks(text)
    for (i, piece) in pieces.enumerated() { send(["type": "clipboard", "text": piece, "more": i < pieces.count - 1]) }
  }

  private func send(_ message: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: message) else { return }
    live.withLockUnchecked { $0 }?.send(.string(String(decoding: data, as: UTF8.self))) { _ in }
  }

  private func receive(_ task: URLSessionWebSocketTask) {
    task.receive { [weak self] result in
      guard let self, task === self.task else { return }
      if case .success = result { self.heard = .now }
      switch result {
      case .success(.data(let data)):
        if let media = MediaMessage(data) { self.onMedia(media) }
      case .success(.string(let text)):
        self.control(text)
      case .success:
        break
      case .failure(let error):
        self.fail(task, error)
        return
      }
      self.receive(task)
    }
  }

  private func fail(_ task: URLSessionTask, _ error: Error) {
    guard task === self.task else { return }
    if (task.response as? HTTPURLResponse)?.statusCode == 401 { return end(.unpaired) }
    if trust.sawAnother { return end(.changed) }
    lost(explain(error))
  }

  /// A pending receive is not always told when the connection fails early, but this always runs.
  func urlSession(_: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    fail(task, error ?? URLError(.networkConnectionLost))
  }

  private func control(_ text: String) {
    let received = CACurrentMediaTime()
    guard let message = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { return }
    switch message["type"] as? String {
    case "started":
      live.withLockUnchecked { $0 = task }
      started = true
      retry.succeeded()
      askClock()
      onStarted()
    case "clock":
      if let id = message["id"] as? Int, let sent = clockSent.removeValue(forKey: id), let us = message["us"] as? Double {
        clock.add(sent: sent, received: received, host: us / 1e6)
      }
    case "clipboard":
      if let text = clipboard.add(message["text"] as? String ?? "", more: message["more"] as? Bool ?? false) { onClipboard(text) }
    case "cursor":
      if let state = message["state"] as? String { onCursor(state) }
    case "error":
      if message["status"] as? Int == 409 { return end(.message("The connection was lost. Meanwhile the stream ended or another device took over.")) }
      end(.message(message["text"] as? String ?? "The host refused the stream."))
    case "kicked":
      end(.message("Another device took over the stream."))
    case "ended":
      end(.message("The stream ended: \(message["reason"] as? String ?? "no reason given")."))
    default:
      break
    }
  }

  private var clockID = 0

  private func askClock() {
    clockID += 1
    clockSent = [clockID: CACurrentMediaTime()]  // a late reply is a useless sample
    send(["type": "clock", "id": clockID])
  }

  private func end(_ reason: StreamFailure?) {
    guard !ended else { return }
    ended = true
    task?.cancel(with: .normalClosure, reason: nil)
    session?.finishTasksAndInvalidate()
    session = nil  // so that disconnect() lets the goodbye out
    disconnect()
    if let reason { onEnded(reason) }
  }

  func urlSession(_: URLSession, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
    trust.answer(challenge)  // the token is only sent after this, so an impostor never sees it
  }
}
