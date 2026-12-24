using System.Globalization;

namespace Skylight.Core;

/// <summary>What a stream did in one second. Times are in milliseconds, and null when nothing was measured.</summary>
/// <param name="Width">Picture width.</param>
/// <param name="Height">Picture height.</param>
/// <param name="Received">Pictures that arrived and were decoded.</param>
/// <param name="Shown">Pictures that reached the screen.</param>
/// <param name="Late">Pictures that came to the screen noticeably later than they should have.</param>
/// <param name="Mbps">Video bitrate.</param>
/// <param name="LimitMbps">Bitrate that the host allows itself at the moment.</param>
/// <param name="Latency">Typical time from the host's screen to this one.</param>
/// <param name="WorstLatency">Time that 95 % of the pictures stayed under.</param>
/// <param name="Decode">Typical time to decode a picture.</param>
/// <param name="RoundTrip">Time to the host and back.</param>
/// <param name="SoundDelay">Sound waiting to be played, or null when sound is off.</param>
/// <param name="SoundGaps">Interruptions of the sound.</param>
public sealed record StreamStatistics(
  int Width, int Height, int Received, int Shown, int Late, double Mbps, double LimitMbps, double? Latency, double? WorstLatency, double? Decode, double? RoundTrip, int? SoundDelay, int SoundGaps) {
  /// <summary>Lines with a name and a value, separated by a tab.</summary>
  public string ToText() {
    static string Ms(double? value) => value is { } ms ? string.Create(CultureInfo.InvariantCulture, $"{ms:F1} ms") : "–";
    // The clocks of both sides are matched during the first moments, and until then the result can even be negative.
    var latency = Latency is >= 0 ? $"{Ms(Latency)} (95% under {Ms(WorstLatency)})" : "–";
    return string.Join('\n',
      $"Picture\t{Width} × {Height}",
      $"Frame rate\t{Shown} fps",
      $"Late frames\t{Late}",
      $"Unused frames\t{Math.Max(0, Received - Shown)}",
      string.Create(CultureInfo.InvariantCulture, $"Bitrate\t{Mbps:F1} of {LimitMbps:F0} Mbps"),
      $"Latency\t{latency}",
      $"Decoding\t{Ms(Decode)}",
      $"Network round trip\t{Ms(RoundTrip)}",
      $"Sound\t{(SoundDelay is { } delay ? $"{delay} ms buffered, {SoundGaps} gaps" : "off")}");
  }
}
