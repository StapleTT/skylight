import Foundation

/// The user's settings. They apply from the next connection. The dashboard in the browser has the same ones.
public struct StreamSettings: Equatable {
  /// Names under which they are saved.
  public enum Key {
    public static let limit = "limitMbps", scale = "scale", fullscreen = "fullscreen", statistics = "statistics", keepAwake = "keepAwake"
    public static let scrollSpeed = "scrollSpeed", sound = "sound", clipboard = "clipboard"
  }

  /// Highest video bitrates in megabits per second, the usual one first. The host goes below them when the network needs it.
  public static let limits = [50, 20, 10, 5, 2]
  /// Scaling of windows on a virtual screen in percent, or 0 for that of this Mac.
  public static let scales = [0, 100, 125, 150, 175, 200, 250, 300]
  public static let scrollSpeeds = 25.0...300.0

  /// Highest video bitrate for hosts without one of their own.
  public var limitMbps = 50
  public var scale = 0
  /// Whether streams start in fullscreen.
  public var fullscreen = true
  /// Whether streams start with their statistics on screen.
  public var statistics = false
  /// Whether the display stays on during a stream.
  public var keepAwake = true
  /// Speed of trackpad scrolling in percent.
  public var scrollSpeed = 100.0
  /// Whether this Mac plays the host's sound.
  public var sound = true
  /// Whether copied text goes to the other side.
  public var clipboard = true

  public init() {}

  /// Read what is saved. Values that make no sense become good ones.
  public init(_ saved: UserDefaults) {
    func value<Value>(_ key: String, _ usual: Value) -> Value { saved.object(forKey: key) as? Value ?? usual }
    let limit = value(Key.limit, limitMbps)
    if Self.limits.contains(limit) { limitMbps = limit }
    let percent = value(Key.scale, scale)
    if Self.scales.contains(percent) { scale = percent }
    fullscreen = value(Key.fullscreen, fullscreen)
    statistics = value(Key.statistics, statistics)
    keepAwake = value(Key.keepAwake, keepAwake)
    scrollSpeed = min(max(value(Key.scrollSpeed, scrollSpeed), Self.scrollSpeeds.lowerBound), Self.scrollSpeeds.upperBound)
    sound = value(Key.sound, sound)
    clipboard = value(Key.clipboard, clipboard)
  }
}
