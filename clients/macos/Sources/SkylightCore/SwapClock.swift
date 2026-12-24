import Foundation

/// Works out when to swap pictures so the swap falls between two refreshes of the screen.
///
/// Synced presents never tear, but macOS keeps them back for two refreshes or more. Unsynced ones reach the screen a few
/// steady milliseconds after they are asked for, in the middle of a refresh. Asking that much earlier avoids both.
public struct SwapClock {
  private var refresh = 0.0
  /// Seconds between two refreshes.
  public private(set) var period = 1.0 / 60
  /// Seconds between asking for a swap and seeing it, learned from the swaps so far.
  public private(set) var lead = 0.0025

  public init() {}

  /// Take the time of a refresh and the time to the next one.
  public mutating func refreshed(at time: Double, period: Double) {
    guard period > 0 else { return }
    refresh = time
    self.period = period
  }

  /// The first time to ask for a swap that is not before `time`.
  public func swap(notBefore time: Double) -> Double {
    refresh + ((time + lead - refresh) / period).rounded(.up) * period - lead
  }

  /// How far a time is from the nearest refresh; negative before it.
  public func offset(of time: Double) -> Double {
    (time - refresh).remainder(dividingBy: period)
  }

  /// Learn from when a swap reached the screen.
  public mutating func swapped(at time: Double) {
    // Small steps, so one late swap does not matter.
    lead = max(0, min(period / 2, lead + offset(of: time) * 0.05))
  }
}
