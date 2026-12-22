import Foundation
import QuartzCore
import SkylightCore

/// Why a stream ended or never started.
enum StreamFailure: Error {
  /// The host showed another certificate than when it was paired.
  case changed
  /// The host does not know this Mac any more.
  case unpaired
  case message(String)
}

/// One WebSocket stream from a skylight host. Callbacks run on `queue`.
final class StreamConnection: NSObject, URLSessionWebSocketDelegate {
  let queue = DispatchQueue(label: "skylight.connection", qos: .userInteractive)
  var onStarted: () -> Void = {}
  var onMedia: (MediaMessage) -> Void = { _ in }
  var onClipboard: (String) -> Void = { _ in }
  /// The host's cursor changed to a state named as in CSS.
  var onCursor: (String) -> Void = { _ in }
  var onEnded: (StreamFailure) -> Void = { _ in }

  /// Only touched on `queue`.
  private(set) var clock = ClockSync()
  private var clockSent: [Int: Double] = [:]
  private var clockTimer: DispatchSourceTimer?
  private var task: URLSessionWebSocketTask?
  private var session: URLSession?
  private var ended = false
  private var clipboard = ClipboardText.Joiner()
  private let address: HostAddress

  private let trust: PinnedSession

  init(address: HostAddress, fingerprint: String) {
    self.address = address
    trust = PinnedSession(fingerprint: fingerprint)
  }

  func start(_ request: SessionRequest, token: String) {
    guard let url = URL(string: "wss://\(address.authority)/api/browser/stream") else {
      return queue.async { self.end(.message("That address is not valid.")) }
    }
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
  }

  /// End the stream on purpose, so the host restores its monitors at once instead of waiting for a reconnect.
  func close(done: @escaping () -> Void = {}) {
    queue.async {
      guard !self.ended, let task = self.task else { return done() }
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

  func send(_ input: InputMessage) { task?.send(.data(input.data)) { _ in } }

  func sendClipboard(_ text: String) {
    let pieces = ClipboardText.chunks(text)
    for (i, piece) in pieces.enumerated() { send(["type": "clipboard", "text": piece, "more": i < pieces.count - 1]) }
  }

  private func send(_ message: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: message) else { return }
    task?.send(.string(String(decoding: data, as: UTF8.self))) { _ in }
  }

  private func receive(_ task: URLSessionWebSocketTask) {
    task.receive { [weak self] result in
      guard let self, !self.ended else { return }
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
    if (task.response as? HTTPURLResponse)?.statusCode == 401 { return end(.unpaired) }
    end(trust.sawAnother ? .changed : .message(explain(error)))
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
      let timer = DispatchSource.makeTimerSource(queue: queue)
      timer.schedule(deadline: .now(), repeating: 1)
      timer.setEventHandler { [weak self] in self?.askClock() }
      timer.resume()
      clockTimer = timer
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
    clockTimer?.cancel()
    task?.cancel(with: .normalClosure, reason: nil)
    session?.finishTasksAndInvalidate()
    if let reason { onEnded(reason) }
  }

  func urlSession(_: URLSession, didReceive challenge: URLAuthenticationChallenge) async -> (URLSession.AuthChallengeDisposition, URLCredential?) {
    trust.answer(challenge)  // the token is only sent after this, so an impostor never sees it
  }
}
