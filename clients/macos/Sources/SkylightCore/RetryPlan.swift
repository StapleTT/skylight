/// When to try again after a connection dropped.
///
/// Times are uptime, which stands still while the Mac sleeps, so a closed lid does not use up the limit.
public struct RetryPlan {
  /// Seconds after which the stream is given up.
  public static let limit = 120.0
  private var began: Double?

  public init() {}

  /// Seconds to wait before the next attempt, or nil to give up.
  public mutating func next(at time: Double) -> Double? {
    guard let began else {
      began = time
      return 0.25
    }
    return time - began < Self.limit ? 1 : nil
  }

  /// The stream runs again.
  public mutating func succeeded() { began = nil }
}
