namespace Skylight.Core;

/// <summary>When to try again after a connection dropped.</summary>
/// <remarks>Times are in seconds the PC was awake, so a closed lid does not use up the limit.</remarks>
public sealed class RetryPlan {
  /// <summary>Seconds after which the stream is given up.</summary>
  public const double Limit = 120;
  private double? began;

  /// <summary>Seconds to wait before the next attempt, or null to give up.</summary>
  public double? Next(double time) {
    if (began is { } start) return time - start < Limit ? 1 : null;
    began = time;
    return 0.25;
  }

  /// <summary>The stream runs again.</summary>
  public void Succeeded() => began = null;
}
