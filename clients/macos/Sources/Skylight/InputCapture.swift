import AppKit
import SkylightCore

/// Sends the keyboard and mouse to the host while the stream window is in front. Use it from the main thread.
///
/// A local monitor sees ordinary keys. macOS handles shortcuts such as Command-Tab before any app does, so those
/// need an event tap, which only works once the user allows skylight under Accessibility.
final class InputCapture {
  /// Shortcuts that stay on the Mac: Control-Option-Shift with one of these keys.
  enum Shortcut: UInt16 {
    case release = 15  // R
    case fullscreen = 3  // F
    case disconnect = 12  // Q
  }

  private(set) var capturing = false { didSet { if capturing != oldValue { onChange() } } }
  /// True when system shortcuts reach the host as well.
  var hasSystemKeys: Bool { tap != nil }

  private let send: (InputMessage) -> Void
  private let onFullscreen: () -> Void
  private let onDisconnect: () -> Void
  private let onChange: () -> Void
  private weak var window: NSWindow?
  private var state = InputState()
  private var monitor: Any?
  private var tap: CFMachPort?
  private var tapSource: CFRunLoopSource?

  init(
    window: NSWindow, send: @escaping (InputMessage) -> Void, onFullscreen: @escaping () -> Void, onDisconnect: @escaping () -> Void,
    onChange: @escaping () -> Void
  ) {
    self.window = window
    self.send = send
    self.onFullscreen = onFullscreen
    self.onDisconnect = onDisconnect
    self.onChange = onChange
    monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp, .flagsChanged]) { [weak self] event in
      guard let self, let copy = event.cgEvent else { return event }
      return self.handle(copy.type, copy) ? nil : event
    }
  }

  func start() { capturing = true }

  /// Give the keyboard back to the Mac and let go of everything held on the host.
  func release() {
    capturing = false
    state.releaseAll().forEach(send)
  }

  func stop() {
    release()
    if let monitor { NSEvent.removeMonitor(monitor) }
    monitor = nil
    if let tap {
      CGEvent.tapEnable(tap: tap, enable: false)
      CFMachPortInvalidate(tap)
    }
    if let tapSource { CFRunLoopRemoveSource(CFRunLoopGetMain(), tapSource, .commonModes) }
    tap = nil
  }

  /// Start the event tap once the user has allowed it. Cheap enough to call every second.
  func enableSystemKeys() {
    guard tap == nil, AXIsProcessTrusted() else { return }
    let mask = [CGEventType.keyDown, .keyUp, .flagsChanged].reduce(CGEventMask(0)) { $0 | 1 << $1.rawValue }
    let callback: CGEventTapCallBack = { _, type, event, context in
      let capture = Unmanaged<InputCapture>.fromOpaque(context!).takeUnretainedValue()
      if type == .tapDisabledByTimeout || type == .tapDisabledByUserInput {
        if let tap = capture.tap { CGEvent.tapEnable(tap: tap, enable: true) }
        return Unmanaged.passUnretained(event)
      }
      return capture.handle(type, event) ? nil : Unmanaged.passUnretained(event)
    }
    // `stop()` invalidates the tap before this object goes away.
    guard
      let tap = CGEvent.tapCreate(
        tap: .cgSessionEventTap, place: .headInsertEventTap, options: .defaultTap, eventsOfInterest: mask,
        callback: callback, userInfo: Unmanaged.passUnretained(self).toOpaque())
    else { return }
    tapSource = CFMachPortCreateRunLoopSource(nil, tap, 0)
    CFRunLoopAddSource(CFRunLoopGetMain(), tapSource, .commonModes)
    self.tap = tap
    onChange()
  }

  /// Send a key to the host.
  ///
  /// - Returns: True when the Mac must not see the key.
  private func handle(_ type: CGEventType, _ event: CGEvent) -> Bool {
    guard NSApp.isActive, let window, window.isKeyWindow else { return false }
    let code = UInt16(event.getIntegerValueField(.keyboardEventKeycode))
    let flags = event.flags
    if type == .keyDown, flags.isSuperset(of: [.maskControl, .maskAlternate, .maskShift]) {
      let first = event.getIntegerValueField(.keyboardEventAutorepeat) == 0
      switch Shortcut(rawValue: code) {
      case .release:
        if first { capturing ? release() : start() }
        return true
      case .fullscreen:
        if first {
          state.releaseAll().forEach(send)
          onFullscreen()
        }
        return true
      case .disconnect:
        if first { DispatchQueue.main.async(execute: onDisconnect) }  // it stops this event tap
        return true
      case nil:
        // The host has its own shortcuts here: N toggles its cursor and F1-F12 switch displays.
        if capturing, let key = KeyMap.windowsCode(code), key == 0x4E || (0x70...0x7B).contains(key) { return true }
      }
    }
    guard capturing, KeyMap.windowsCode(code) != nil else { return false }

    var modifiers: KeyModifiers = []
    if flags.contains(.maskShift) { modifiers.insert(.shift) }
    if flags.contains(.maskControl) { modifiers.insert(.control) }
    if flags.contains(.maskAlternate) { modifiers.insert(.option) }
    if flags.contains(.maskCommand) { modifiers.insert(.command) }

    if code == KeyMap.capsLock {
      // macOS reports a change of the lock, not a press and a release.
      for down in [true, false] { state.key(code, down: down, modifiers).map(send) }
    } else if let bit = KeyMap.modifierFlags[code] {
      state.key(code, down: flags.rawValue & bit != 0, modifiers).map(send)
    } else {
      state.key(code, down: type == .keyDown, modifiers).map(send)
    }
    return true
  }

  func button(_ button: UInt8, down: Bool) {
    if down, !capturing { start() }
    state.button(button, down: down).map(send)
  }

  func scroll(_ event: NSEvent) {
    state.scroll(vertical: event.scrollingDeltaY, horizontal: -event.scrollingDeltaX, fingers: event.hasPreciseScrollingDeltas).map(send)
  }
}
