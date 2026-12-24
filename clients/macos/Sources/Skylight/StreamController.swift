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
  private let settings: StreamSettings
  private var request: StreamRequest
  private var settled: Timer?  // after the window changed its size
  private var showStatistics: Bool
  private var bitrateKbps: UInt32 = 0  // guarded by `lock`
  private let title: String
  private var opened = false
  private var timer: Timer?
  private var seconds = 0
  private var reconnecting = false
  private var finished = false
  private var awake: NSObjectProtocol?  // keeps the display on

  init(
    host: SavedHost, fingerprint: String, secret: String, settings: StreamSettings, onStarted: @escaping () -> Void,
    onEnded: @escaping (StreamFailure?) -> Void
  ) {
    let screen = NSScreen.main ?? NSScreen.screens[0]
    self.settings = settings
    showStatistics = settings.statistics
    title = host.name
    request = StreamRequest(
      points: settings.fullscreen ? Self.fullscreenSize(of: screen) : Self.windowSize(on: screen), backingScale: screen.backingScaleFactor,
      scale: Self.scale(settings), limitMbps: host.limitMbps ?? settings.limitMbps)
    connection = StreamConnection(address: host.address, fingerprint: fingerprint, secret: secret, request: request)
    clipboard = ClipboardSync(pasteboard: Self.pasteboard) { [connection] in connection.sendClipboard($0) }
    self.onEnded = onEnded
    super.init()
    Self.active = self
    connection.onStarted = { [weak self] in
      DispatchQueue.main.async {
        guard let self, !self.finished else { return }
        onStarted()
        if self.opened { self.resume() } else { self.show() }
      }
    }
    connection.onDropped = { [weak self] in DispatchQueue.main.async { self?.pause() } }
    connection.onEnded = { [weak self] reason in DispatchQueue.main.async { self?.finish(reason) } }
    connection.onFrame = { [weak self] in self?.show($0) ?? true }
    if settings.sound { connection.onSound = { [weak self] in self?.audio.play($0) } }
    connection.onCursor = { [weak self] state in
      DispatchQueue.main.async {
        self?.hostCursor = cursor(for: state)
        #if DEBUG
          Self.log.notice("cursor \(state, privacy: .public)")
        #endif
      }
    }
    if settings.clipboard { connection.onClipboard = { [weak self] text in DispatchQueue.main.async { self?.clipboard.receive(text) } } }

    Self.log.notice("asking for \(self.request.screen, privacy: .public)")
    // The window is there before the first frame, which would otherwise be lost.
    DispatchQueue.main.async {
      self.makeWindow(on: screen)
      if !self.finished { self.connection.start() }
    }
  }

  /// Scaling the user chose for a virtual screen, or nil for that of this Mac.
  private static func scale(_ settings: StreamSettings) -> Double? { settings.scale == 0 ? nil : Double(settings.scale) / 100 }

  /// Disconnect and close the window.
  func close(done: @escaping () -> Void = {}) { finish(nil, done: done) }

  /// The connection dropped. The last picture stays up while it is being restored.
  private func pause() {
    guard !finished, opened else { return }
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
    if visible, awake == nil, settings.keepAwake {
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

  /// Size of the inside of a new window in points.
  private static func windowSize(on screen: NSScreen) -> CGSize {
    let whole = fullscreenSize(of: screen)
    return CGSize(width: (whole.width * 0.75).rounded(), height: (whole.height * 0.75).rounded())
  }

  private func makeWindow(on screen: NSScreen) {
    let content = NSRect(origin: .zero, size: Self.windowSize(on: screen))
    guard let view = StreamView(frame: content) else { return finish(.message("Metal is not available on this Mac.")) }
    let window = NSWindow(contentRect: content, styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
    window.title = title
    window.contentView = view
    window.contentMinSize = NSSize(width: 320, height: 200)
    window.collectionBehavior = .fullScreenPrimary
    window.isReleasedWhenClosed = false
    window.delegate = self
    let input = InputCapture(
      window: window, scrollSpeed: settings.scrollSpeed / 100, send: { [connection] in connection.send($0) },
      onFullscreen: { [weak window] in window?.toggleFullScreen(nil) }, onDisconnect: { [weak self] in self?.close() },
      onStatistics: { [weak self] in
        guard let self else { return }
        self.showStatistics.toggle()
        self.view?.showStatistics(self.showStatistics ? "Measuring…" : nil)
      }, onChange: { [weak self] in self?.showInputState() })
    view.input = input
    view.cursor = hostCursor
    view.onMouse = { [connection] in connection.send($0) }
    self.input = input
    window.center()
    self.window = window
    self.view = view
  }

  private func show() {
    guard let window, let view, let input else { return }
    opened = true
    window.makeKeyAndOrderFront(nil)
    window.makeFirstResponder(view)
    NSApp.activate()
    updateAwake()
    askForSystemKeys()
    input.enableSystemKeys()
    input.start()
    if settings.sound { audio.start() }
    if showStatistics { view.showStatistics("Measuring…") }
    if settings.fullscreen { window.toggleFullScreen(nil) }
    connection.send("key")  // a picture that came before the window was up is gone, and a still screen sends no other
    timer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
      self?.report()
      self?.input?.enableSystemKeys()  // starts working as soon as the user allows it
      if self?.window?.isKeyWindow == true, self?.reconnecting == false { self?.checkClipboard() }  // copied on another device, for example
    }
  }

  private func checkClipboard() { if settings.clipboard { clipboard.check() } }

  func windowDidResize(_: Notification) { resized() }

  func windowDidChangeBackingProperties(_: Notification) { resized() }

  /// Tell the host once the window keeps its size, as each change takes the host a moment.
  private func resized() {
    guard opened else { return }
    settled?.invalidate()
    settled = Timer.scheduledTimer(withTimeInterval: 0.3, repeats: false) { [weak self] _ in
      guard let self, let window = self.window, let view = self.view, !window.isMiniaturized else { return }
      self.request = StreamRequest(
        visit: self.request.visit, points: view.bounds.size, backingScale: window.backingScaleFactor, scale: Self.scale(self.settings),
        limitMbps: self.request.limitMbps)
      self.connection.resize(self.request)
    }
  }

  func windowWillClose(_: Notification) { finish(nil) }

  func windowDidBecomeKey(_: Notification) {
    guard !reconnecting else { return }  // `resume()` catches up
    guard opened else { return }
    input?.start()
    checkClipboard()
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
    view?.showHint("⌃⌥⇧Q disconnect   ⌃⌥⇧F fullscreen   ⌃⌥⇧S statistics   ⌃⌥⇧R \(input.capturing ? "release" : "use") keyboard", for: input.capturing ? 5 : nil)
  }

  private func finish(_ reason: StreamFailure?, done: @escaping () -> Void = {}) {
    guard !finished else { return done() }
    finished = true
    Self.active = nil
    timer?.invalidate()
    timer = nil
    settled?.invalidate()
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

  /// Decode and show a frame. Runs on the connection queue. Returns false when a key frame is needed.
  private func show(_ frame: HostMessage) -> Bool {
    guard let view else { return true }
    let begin = CACurrentMediaTime()
    guard let pixels = decoder.decode(frame.payload) else { return false }
    let decoded = CACurrentMediaTime()
    let clock = connection.clock
    lock.withLock {
      bitrateKbps = frame.bitrateKbps
      stats.received += 1
      stats.bytes += frame.payload.count
      stats.decode.append(decoded - begin)
      if let now = clock.hostTime(at: begin) { stats.arrival.append(now - frame.encoded) }
    }
    view.show(.init(pixels: pixels, captured: frame.isRepeat ? .nan : frame.presented) { [weak self] time in
      guard let self, time > 0 else { return }  // 0 means the picture was never shown
      let age = frame.isRepeat ? nil : clock.hostTime(at: time).map { $0 - frame.presented }
      let offset = self.view?.refreshOffset(of: time)
      self.lock.withLock {
        self.stats.shownAt.append(time)
        self.stats.display.append(time - decoded)
        if let age { self.stats.latency.append(age) }
        if let offset { self.stats.offset.append(offset) }
      }
    })
    return true
  }

  private func report() {
    let (last, limit) = lock.withLock {
      defer { stats = Stats() }
      return (stats, bitrateKbps)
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
    let line = "\(last.shownAt.count) fps, \(megabits) of \(limit / 1000) Mbps, decode \(ms(last.decode, 0.5)) ms, latency \(ms(last.latency, 0.5)) ms (p95 \(ms(last.latency, 0.95)))"
    let arrival = ms(last.arrival, 0.5)
    let display = ms(last.display, 0.5)
    let offset = "\(ms(last.offset, 0.05)) to \(ms(last.offset, 0.95))"
    let sound = audio.queue.report()
    let picture = view?.picture ?? .zero
    if showStatistics { view?.showStatistics("\(Int(picture.width)) × \(Int(picture.height)), \(line), sound \(sound.bufferedFrames / 48) ms behind") }
    seconds += 1
    if seconds % 5 == 0, last.received > 0 { connection.send("stats \(line)") }  // for whoever looks at the host
    let heard = "audio delay \(sound.bufferedFrames / 48) of \(sound.targetFrames / 48) ms, \(sound.gaps) gaps, \(sound.skips) skips"
    connection.queue.async { [connection] in
      let trip = connection.clock.roundTrip.map { String(format: "%.1f", $0 * 1000) } ?? "–"
      Self.log.notice("\(line, privacy: .public), received \(last.received), \(hitches) hitches, longest \(ms(steps, 1), privacy: .public) ms, arrival \(arrival, privacy: .public) ms, display \(display, privacy: .public) ms, off refresh \(offset, privacy: .public) ms, round trip \(trip, privacy: .public) ms, view \(size, privacy: .public), \(heard, privacy: .public)")
    }
  }
}
