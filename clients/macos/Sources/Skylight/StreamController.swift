import AppKit
import ApplicationServices
import SkylightCore
import os

/// Runs one stream in its own window. Use it from the main thread.
final class StreamController: NSObject, NSWindowDelegate {
  /// The running stream, if any.
  private(set) static weak var active: StreamController?
  static let log = Logger(subsystem: "io.github.staplett.skylight.client", category: "stream")

  /// Numbers for one second of streaming. Guarded by `lock`.
  private struct Stats {
    var received = 0
    var shownAt: [Double] = []
    var bytes = 0
    var decode: [Double] = []
    var arrival: [Double] = []  // age when received
    var display: [Double] = []  // from decoded to on screen
    var latency: [Double] = []
    var offset: [Double] = []  // from the nearest refresh to the swap; a tear shows this far down the screen
  }

  private let connection: StreamConnection
  private let decoder = VideoDecoder()
  private let audio = AudioPlayer()
  private let clipboard: ClipboardSync
  private let onEnded: (StreamFailure?) -> Void
  private let lock = NSLock()
  private var stats = Stats()
  private var lastShown = 0.0  // main thread only
  private var window: NSWindow?
  private var view: StreamView?
  private var hostCursor = NSCursor.arrow { didSet { view?.cursor = hostCursor } }
  private var input: InputCapture?
  private let pictureSize: CGSize
  private var title = ""
  private var timer: Timer?
  private var reconnecting = false
  private var finished = false
  private var awake: NSObjectProtocol?  // keeps the display on
  private var waitingForKeyframe = true  // connection queue only
  private var lastKeyframeRequest = 0.0  // connection queue only

  init(
    host: SavedHost, fingerprint: String, token: String, onStarted: @escaping () -> Void, onEnded: @escaping (StreamFailure?) -> Void
  ) {
    let screen = NSScreen.main ?? NSScreen.screens[0]
    let request = SessionRequest(
      clientID: UUID().uuidString, points: Self.fullscreenSize(of: screen), backingScale: screen.backingScaleFactor, fps: min(screen.maximumFramesPerSecond, 120),
      bitrateKbps: host.bitrateKbps ?? 0)
    pictureSize = CGSize(width: request.width, height: request.height)
    connection = StreamConnection(address: host.address, fingerprint: fingerprint)
    clipboard = ClipboardSync(pasteboard: Self.pasteboard) { [connection] in connection.sendClipboard($0) }
    self.onEnded = onEnded
    super.init()
    Self.active = self
    connection.onStarted = { [weak self] in
      DispatchQueue.main.async {
        guard let self, !self.finished else { return }
        onStarted()
        if self.window == nil { self.openWindow(title: host.name) } else { self.resume() }
      }
    }
    connection.onDropped = { [weak self] in
      self?.waitingForKeyframe = true
      DispatchQueue.main.async { self?.pause() }
    }
    connection.onEnded = { [weak self] reason in DispatchQueue.main.async { self?.finish(reason) } }
    connection.onMedia = { [weak self] in self?.media($0) }
    connection.onCursor = { [weak self] state in
      DispatchQueue.main.async {
        self?.hostCursor = cursor(for: state)
        #if DEBUG
          Self.log.notice("cursor \(state, privacy: .public)")
        #endif
      }
    }
    connection.onClipboard = { [weak self] text in DispatchQueue.main.async { self?.clipboard.receive(text) } }

    Self.log.notice("asking for \(request.width)x\(request.height)@\(request.fps), scale \(request.scale)")
    connection.start(request, token: token)
  }

  /// Disconnect and close the window.
  func close(done: @escaping () -> Void = {}) { finish(nil, done: done) }

  /// The connection dropped. The last picture stays up while it is being restored.
  private func pause() {
    guard !finished else { return }
    reconnecting = true
    input?.release()  // the host let go of everything too
    showInputState()
  }

  private func resume() {
    reconnecting = false
    input?.release()  // whatever was pressed meanwhile never reached the host
    if window?.isKeyWindow == true { input?.start() }
    showInputState()
  }

  /// Keep the display on while the picture is in sight: watching the host does not count as using the Mac.
  private func updateAwake() {
    let visible = window?.occlusionState.contains(.visible) == true
    if visible, awake == nil {
      awake = ProcessInfo.processInfo.beginActivity(options: [.userInitiated, .idleDisplaySleepDisabled], reason: "Showing a stream")
    } else if !visible, let activity = awake {
      ProcessInfo.processInfo.endActivity(activity)
      awake = nil
    }
  }

  func windowDidChangeOcclusionState(_: Notification) { updateAwake() }

  /// Size of a fullscreen window in points. Beside a notch it starts below the menu bar, which is a little taller than the notch.
  private static func fullscreenSize(of screen: NSScreen) -> CGSize {
    var size = screen.frame.size
    if screen.safeAreaInsets.top > 0 { size.height -= max(screen.safeAreaInsets.top, screen.frame.maxY - screen.visibleFrame.maxY) }
    return size
  }

  private func openWindow(title: String) {
    guard window == nil, let screen = NSScreen.main else { return }
    let shape = Self.fullscreenSize(of: screen)
    let content = NSRect(x: 0, y: 0, width: shape.width * 0.75, height: shape.height * 0.75)
    guard let view = StreamView(frame: content, pictureSize: pictureSize) else { return finish(.message("Metal is not available on this Mac.")) }
    let window = NSWindow(contentRect: content, styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
    window.title = title
    self.title = title
    window.contentView = view
    window.contentAspectRatio = shape
    window.collectionBehavior = .fullScreenPrimary
    window.isReleasedWhenClosed = false
    window.delegate = self
    let input = InputCapture(
      window: window, send: { [connection] in connection.send($0) }, onFullscreen: { [weak window] in window?.toggleFullScreen(nil) },
      onDisconnect: { [weak self] in self?.close() },
      onChange: { [weak self] in self?.showInputState() })
    view.input = input
    view.cursor = hostCursor  // may have been reported before the window opened
    view.onMouse = { [connection] in connection.send($0) }
    self.input = input
    window.center()
    self.window = window
    self.view = view
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(view)
    NSApp.activate()
    updateAwake()
    askForSystemKeys()
    input.enableSystemKeys()
    input.start()
    audio.start()
    #if DEBUG
      if ProcessInfo.processInfo.environment["SKYLIGHT_TEST_FULLSCREEN"] != nil { window.toggleFullScreen(nil) }
    #endif
    connection.requestKeyframe()  // frames that came before the window were dropped
    timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
      self?.report()
      self?.input?.enableSystemKeys()  // starts working as soon as the user allows it
      if self?.window?.isKeyWindow == true, self?.reconnecting == false { self?.clipboard.check() }  // copied on another device, for example
    }
  }

  func windowWillClose(_: Notification) { finish(nil) }

  func windowDidBecomeKey(_: Notification) {
    guard !reconnecting else { return }  // `resume()` catches up
    input?.start()
    clipboard.check()
  }

  /// Test runs get a pasteboard of their own, so they never see or replace what the user copied.
  private static var pasteboard: NSPasteboard {
    #if DEBUG
      if HostStore.testing { return NSPasteboard(name: .init("skylight.test")) }
    #endif
    return .general
  }

  func windowDidResignKey(_: Notification) { input?.release() }

  /// Keep the Mac's menu bar from sliding over the host's own bar at the top edge.
  func window(_: NSWindow, willUseFullScreenPresentationOptions _: NSApplication.PresentationOptions = []) -> NSApplication.PresentationOptions {
    [.fullScreen, .hideMenuBar, .hideDock]
  }

  /// Have macOS explain once per launch that system shortcuts need the Accessibility permission.
  private func askForSystemKeys() {
    #if DEBUG
      if HostStore.testing { return }
    #endif
    _ = Self.askedForSystemKeys
  }

  private static let askedForSystemKeys = AXIsProcessTrustedWithOptions([kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary)

  private func showInputState() {
    guard let input else { return }
    if reconnecting {
      window?.title = "\(title) – reconnecting…"
      view?.showHint("Connection lost. Reconnecting…   ⌃⌥⇧Q disconnect", for: nil)
      return
    }
    let hint = !input.capturing ? "click to control" : input.hasSystemKeys ? "⌃⌥⇧R releases the keyboard" : "⌃⌥⇧R releases the keyboard, system shortcuts stay on the Mac"
    window?.title = "\(title) – \(hint)"
    // The title is out of sight in fullscreen.
    view?.showHint("⌃⌥⇧Q disconnect   ⌃⌥⇧F fullscreen   ⌃⌥⇧R \(input.capturing ? "release" : "use") keyboard", for: input.capturing ? 5 : nil)
  }

  private func finish(_ reason: StreamFailure?, done: @escaping () -> Void = {}) {
    finished = true
    Self.active = nil
    timer?.invalidate()
    timer = nil
    audio.stop()
    input?.stop()
    input = nil
    window?.delegate = nil
    window?.close()
    window = nil
    updateAwake()
    connection.onEnded = { _ in }
    connection.close(done: done)  // after the releases above are on their way
    onEnded(reason)
  }

  /// Decode and show one message. Runs on the connection queue.
  private func media(_ message: MediaMessage) {
    if case .audio(let packet) = message { return audio.play(packet) }
    guard case .video(let idr, let pts, let frame) = message, let view else { return }
    if waitingForKeyframe, !idr { return }
    let begin = CACurrentMediaTime()
    guard let pixels = decoder.decode(frame) else {
      waitingForKeyframe = true
      if begin - lastKeyframeRequest > 0.5 {
        lastKeyframeRequest = begin
        connection.requestKeyframe()
      }
      return
    }
    waitingForKeyframe = false
    let decoded = CACurrentMediaTime()
    let clock = connection.clock
    let sent = Double(pts) / 1e6
    lock.withLock {
      stats.received += 1
      stats.bytes += frame.count
      stats.decode.append(decoded - begin)
      if let now = clock.hostTime(at: begin) { stats.arrival.append(now - sent) }
    }
    view.show(.init(pixels: pixels) { [weak self] time in
      guard let self, time > 0 else { return }  // 0 means the picture was never shown
      let age = clock.hostTime(at: time).map { $0 - sent }
      let offset = self.view?.refreshOffset(of: time)
      self.lock.withLock {
        self.stats.shownAt.append(time)
        self.stats.display.append(time - decoded)
        if let age { self.stats.latency.append(age) }
        if let offset { self.stats.offset.append(offset) }
      }
    })
  }

  private func report() {
    let last = lock.withLock {
      defer { stats = Stats() }
      return stats
    }
    func ms(_ values: [Double], _ part: Double) -> String {
      let sorted = values.sorted()
      return sorted.isEmpty ? "–" : String(format: "%.1f", sorted[min(sorted.count - 1, Int(Double(sorted.count) * part))] * 1000)
    }
    let megabits = String(format: "%.1f", Double(last.bytes) * 8 / 1e6)
    let size = view.map { "\(Int($0.convertToBacking($0.bounds).width))x\(Int($0.convertToBacking($0.bounds).height))" } ?? ""
    // Even pacing matters as much as the rate: a picture that stays for two refreshes is a visible hitch.
    let times = ([lastShown] + last.shownAt.sorted()).filter { $0 > 0 }
    lastShown = times.last ?? 0
    let steps = zip(times.dropFirst(), times).map { $0 - $1 }
    let hitches = steps.filter { $0 > 0.025 }.count
    let line = "\(last.shownAt.count) fps, \(megabits) Mbps, decode \(ms(last.decode, 0.5)) ms, latency \(ms(last.latency, 0.5)) ms (p95 \(ms(last.latency, 0.95)))"
    let arrival = ms(last.arrival, 0.5)
    let display = ms(last.display, 0.5)
    let offset = "\(ms(last.offset, 0.05)) to \(ms(last.offset, 0.95))"
    window?.subtitle = line
    let sound = audio.queue.report()
    let heard = "audio delay \(sound.bufferedFrames / 48) of \(sound.targetFrames / 48) ms, \(sound.gaps) gaps, \(sound.skips) skips"
    connection.queue.async { [connection] in
      let trip = connection.clock.roundTrip.map { String(format: "%.1f", $0 * 1000) } ?? "–"
      Self.log.notice("\(line, privacy: .public), received \(last.received), \(hitches) hitches, longest \(ms(steps, 1), privacy: .public) ms, arrival \(arrival, privacy: .public) ms, display \(display, privacy: .public) ms, off refresh \(offset, privacy: .public) ms, round trip \(trip, privacy: .public) ms, view \(size, privacy: .public), \(heard, privacy: .public)")
    }
  }
}
